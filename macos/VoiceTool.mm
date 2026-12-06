#import "SpeechEngine.h"
#include <cstdio>
#include <mutex>
#include <cmath>
#include <chrono>

struct Capture {
    std::mutex mutex;
    AVAudioFile *__strong file;
    NSError *__strong error;
    bool done = false;
    uint64_t frames = 0;
    double energy = 0;
    bool providerMarker = false;
    std::chrono::steady_clock::time_point started;
    double firstAudioMs = -1;
};

@interface SPCancellationObserver : NSObject <AVSpeechSynthesizerDelegate> {
@public
    std::atomic<bool> cancelled;
}
@end
@implementation SPCancellationObserver
- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didCancelSpeechUtterance:(AVSpeechUtterance *)utterance {
    cancelled = true;
}
@end

static int Fail(NSString *message) { fprintf(stderr, "%s\n", message.UTF8String); return 1; }

int main(int argc, const char **argv) { @autoreleasepool {
    NSArray<NSString *> *args = NSProcessInfo.processInfo.arguments;
    if (argc == 3 && [args[1] isEqual:@"profiles"]) {
        NSMutableArray *profiles = [NSMutableArray new];
        for (NSDictionary *profile in SPVoiceManifest(args[2])) {
            NSMutableDictionary *details = [profile mutableCopy];
            if ([profile[@"backend"] isEqual:@"apple"]) {
                AVSpeechSynthesisVoice *voice = SPAppleVoiceForProfile(profile);
                details[@"baseVoice"] = voice.name ?: @"Unavailable";
                details[@"baseIdentifier"] = voice.identifier ?: @"";
                details[@"quality"] = @(voice.quality);
            } else details[@"baseVoice"] = profile[@"character"] ?: profile[@"model"];
            [profiles addObject:details];
        }
        NSData *data = [NSJSONSerialization dataWithJSONObject:profiles options:NSJSONWritingPrettyPrinted error:nil];
        [NSFileHandle.fileHandleWithStandardOutput writeData:data]; return 0;
    }
    if (argc == 2 && [args[1] isEqual:@"list"]) {
        for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices)
            printf("%s\t%s\t%s\n", voice.identifier.UTF8String, voice.name.UTF8String, voice.language.UTF8String);
        return 0;
    }
    if (argc == 2 && [args[1] isEqual:@"refresh"]) {
        [AVSpeechSynthesisProviderVoice updateSpeechVoices]; return 0;
    }
    if (argc == 6 && [args[1] isEqual:@"synthesize"]) {
        NSError *error;
        SPSpeechRequest *request = SPParseSpeech(args[4], &error);
        if (!request) return Fail(error.localizedDescription);
        std::atomic<uint64_t> generation{1};
        CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
        auto audio = SPGenerate(args[2], args[3], request, generation, 1, &error);
        if (!audio || audio->empty()) return Fail(error.localizedDescription ?: @"No speech generated");
        if (!SPWriteWave(args[5], *audio, &error)) return Fail(error.localizedDescription);
        printf("Generated %.2fs of native speech in %.2fs; %zu samples at 22050 Hz.\n",
            audio->size()/SPSampleRate, CFAbsoluteTimeGetCurrent()-start, audio->size());
        return 0;
    }
    BOOL cancelTest = argc == 3 && [args[1] isEqual:@"system-cancel-test"];
    if ((argc == 5 && [args[1] isEqual:@"system-test"]) || cancelTest) {
        AVSpeechSynthesisVoice *chosen;
        for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices)
            if ([voice.name isEqual:args[2]] || [voice.identifier isEqual:args[2]]) { chosen = voice; break; }
        if (!chosen) return Fail(@"The requested voice is not visible to AVSpeechSynthesizer.");
        AVSpeechSynthesizer *synthesizer = [AVSpeechSynthesizer new];
        SPCancellationObserver *observer = [SPCancellationObserver new];
        synthesizer.delegate = observer;
        if (cancelTest) {
            NSString *longText = [@"" stringByPaddingToLength:400 withString:@"This is a cancellation test. " startingAtIndex:0];
            AVSpeechUtterance *longUtterance = [AVSpeechUtterance speechUtteranceWithString:longText];
            longUtterance.voice = chosen;
            [synthesizer speakUtterance:longUtterance];
            [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.3]];
            [synthesizer stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
            NSDate *cancelDeadline = [NSDate dateWithTimeIntervalSinceNow:10];
            while (!observer->cancelled && cancelDeadline.timeIntervalSinceNow > 0)
                [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
            if (!observer->cancelled) return Fail(@"macOS did not report cancellation.");
        }
        AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:
            cancelTest ? @"The next line works after cancellation." : args[3]];
        utterance.voice = chosen;
        BOOL requireMarker = [chosen.name hasPrefix:@"Spoken Players "];
        NSString *bookmark = [@"SpokenPlayers:" stringByAppendingString:chosen.identifier.pathExtension];
        auto capture = std::make_shared<Capture>();
        capture->started = std::chrono::steady_clock::now();
        [synthesizer writeUtterance:utterance toBufferCallback:^(AVAudioBuffer *buffer) {
            if (![buffer isKindOfClass:AVAudioPCMBuffer.class]) return;
            AVAudioPCMBuffer *pcm = (AVAudioPCMBuffer *)buffer;
            std::lock_guard<std::mutex> lock(capture->mutex);
            if (pcm.frameLength == 0) { capture->done = true; return; }
            if (pcm.floatChannelData) {
                for (AVAudioFrameCount i = 0; i < pcm.frameLength; ++i) {
                    float sample = pcm.floatChannelData[0][i]; capture->energy += sample*sample;
                    if (capture->firstAudioMs < 0 && fabs(sample) > 0.00001)
                        capture->firstAudioMs = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now()-capture->started).count();
                }
            }
            if (cancelTest) { capture->frames += pcm.frameLength; return; }
            NSError *writeError;
            if (!capture->file) capture->file = [[AVAudioFile alloc] initForWriting:[NSURL fileURLWithPath:args[4]] settings:pcm.format.settings error:&writeError];
            if (capture->file && [capture->file writeFromBuffer:pcm error:&writeError]) capture->frames += pcm.frameLength;
            if (writeError) capture->error = writeError;
        } toMarkerCallback:^(NSArray<AVSpeechSynthesisMarker *> *markers) {
            std::lock_guard<std::mutex> lock(capture->mutex);
            for (AVSpeechSynthesisMarker *marker in markers)
                if (marker.mark == AVSpeechSynthesisMarkerMarkBookmark && [marker.bookmarkName isEqual:bookmark]) capture->providerMarker = true;
        }];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:60];
        while (deadline.timeIntervalSinceNow > 0) {
            { std::lock_guard<std::mutex> lock(capture->mutex); if (capture->done || capture->error) break; }
            [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
        }
        std::lock_guard<std::mutex> lock(capture->mutex);
        if (!capture->done || capture->error || !capture->frames) return Fail(capture->error.localizedDescription ?: @"System speech timed out or produced no audio.");
        double rms = sqrt(capture->energy/capture->frames);
        if (!std::isfinite(rms) || rms < 0.00001) return Fail(@"System speech produced silent or invalid audio.");
        if (requireMarker && !capture->providerMarker) return Fail(@"The requested provider did not confirm synthesis; macOS may have used a fallback voice.");
        printf("First audio: %.1f ms; total: %.1f ms.\n", capture->firstAudioMs,
            std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now()-capture->started).count());
        printf("System speech passed: %llu frames via AVSpeechSynthesizer, RMS %.5f%s%s.\n", capture->frames, rms,
            requireMarker ? "; requested provider confirmed" : "",
            cancelTest ? "; cancellation and the following utterance passed" : "");
        return 0;
    }
    fprintf(stderr, "Usage: voice-tool list | refresh | profiles RESOURCES | synthesize RESOURCES MODEL TEXT WAV | system-test VOICE TEXT WAV | system-cancel-test VOICE\n");
    return 2;
} }
