#import "SpeechEngine.h"
#ifdef SP_APPLE_EXTENSION
#import "AppleSpeechIPC.h"
#endif
#include <algorithm>
#include <cmath>
#include <mutex>

static NSError *SPAppleError(NSString *message) {
    return [NSError errorWithDomain:@"SpokenPlayers.Apple" code:1 userInfo:@{NSLocalizedDescriptionKey:message}];
}

AVSpeechSynthesisVoice *SPAppleVoiceForProfile(NSDictionary *profile) {
    AVSpeechSynthesisVoice *best;
    NSInteger bestScore = NSIntegerMin;
    NSArray *preferences = profile[@"voices"];
    AVSpeechSynthesisVoiceGender gender = [profile[@"sex"] isEqual:@"female"] ?
        AVSpeechSynthesisVoiceGenderFemale : AVSpeechSynthesisVoiceGenderMale;
    for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices) {
        if (![voice.identifier hasPrefix:@"com.apple.voice."] || ![voice.language hasPrefix:@"en-"] || voice.gender != gender) continue;
        NSUInteger rank = [preferences indexOfObject:voice.name];
        NSInteger score = voice.quality*1000 + (rank == NSNotFound ? 0 : 100-(NSInteger)rank);
        if (!best || score > bestScore) { best = voice; bestScore = score; }
    }
    return best;
}

struct AppleCapture {
    std::mutex mutex;
    std::vector<float> samples;
    double sampleRate = 0;
    bool done = false;
    NSError *__strong error;
};

static std::shared_ptr<std::vector<float>> SPConvertAppleAudio(const AppleCapture &capture, NSError **error) {
    auto result = std::make_shared<std::vector<float>>();
    if (capture.samples.empty()) return result;
    AVAudioFormat *source = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32
        sampleRate:capture.sampleRate channels:1 interleaved:NO];
    AVAudioFormat *target = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32
        sampleRate:SPSampleRate channels:1 interleaved:NO];
    AVAudioPCMBuffer *input = [[AVAudioPCMBuffer alloc] initWithPCMFormat:source frameCapacity:(AVAudioFrameCount)capture.samples.size()];
    input.frameLength = (AVAudioFrameCount)capture.samples.size();
    memcpy(input.floatChannelData[0], capture.samples.data(), capture.samples.size()*sizeof(float));
    AVAudioConverter *converter = [[AVAudioConverter alloc] initFromFormat:source toFormat:target];
    converter.sampleRateConverterQuality = AVAudioQualityMax;
    AVAudioPCMBuffer *output = [[AVAudioPCMBuffer alloc] initWithPCMFormat:target
        frameCapacity:(AVAudioFrameCount)ceil(capture.samples.size()*SPSampleRate/capture.sampleRate)+256];
    __block BOOL supplied = NO;
    auto status = [converter convertToBuffer:output error:error withInputFromBlock:
        ^AVAudioBuffer *(AVAudioPacketCount packets, AVAudioConverterInputStatus *inputStatus) {
            if (supplied) { *inputStatus = AVAudioConverterInputStatus_EndOfStream; return nil; }
            supplied = YES; *inputStatus = AVAudioConverterInputStatus_HaveData; return input;
        }];
    if (status == AVAudioConverterOutputStatus_Error) return nullptr;
    result->assign(output.floatChannelData[0], output.floatChannelData[0]+output.frameLength);
    return result;
}

std::shared_ptr<std::vector<float>> SPGenerateApple(NSDictionary *profile,
    SPSpeechRequest *request, const std::atomic<uint64_t> &generation, uint64_t expected, NSError **error) {
#ifdef SP_APPLE_EXTENSION
    return SPGenerateAppleRemote(profile, request, generation, expected, error);
#else
    auto output = std::make_shared<std::vector<float>>();
    AVSpeechSynthesisVoice *voice = SPAppleVoiceForProfile(profile);
    if (!voice) { if (error) *error = SPAppleError(@"No matching English Apple voice is installed. Add voices in System Settings > Accessibility > Read & Speak."); return nullptr; }
    AVSpeechSynthesizer *synthesizer = [AVSpeechSynthesizer new];
    for (SPSpeechPart *part in request.parts) {
        if (generation.load() != expected) return std::make_shared<std::vector<float>>();
        if (part.silence > 0) { output->insert(output->end(), (size_t)(part.silence*SPSampleRate), 0); continue; }
        if (![part.text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length) continue;
        AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:part.text];
        utterance.voice = voice;
        float variation = request.speaker == 0 ? 0 : ((request.speaker-1)%5-2)*0.15f;
        float semitones = [profile[@"pitch"] floatValue]+part.pitch+variation;
        utterance.pitchMultiplier = std::clamp(powf(2, semitones/12), 0.5f, 2.f);
        utterance.rate = std::clamp(AVSpeechUtteranceDefaultSpeechRate*[profile[@"pace"] floatValue]*part.speed,
            AVSpeechUtteranceMinimumSpeechRate, AVSpeechUtteranceMaximumSpeechRate);
        utterance.volume = std::clamp(part.gain, 0.f, 1.f);
        auto capture = std::make_shared<AppleCapture>();
        [synthesizer writeUtterance:utterance toBufferCallback:^(AVAudioBuffer *buffer) {
            if (![buffer isKindOfClass:AVAudioPCMBuffer.class]) return;
            AVAudioPCMBuffer *pcm = (AVAudioPCMBuffer *)buffer;
            std::lock_guard<std::mutex> lock(capture->mutex);
            if (!pcm.frameLength) { capture->done = true; return; }
            if (capture->sampleRate && capture->sampleRate != pcm.format.sampleRate) {
                capture->error = SPAppleError(@"Apple voice changed sample rate during a line."); return;
            }
            capture->sampleRate = pcm.format.sampleRate;
            UInt32 channels = pcm.format.channelCount;
            for (AVAudioFrameCount frame = 0; frame < pcm.frameLength; ++frame) {
                float sample = 0;
                for (UInt32 channel = 0; channel < channels; ++channel) {
                    UInt32 index = pcm.format.isInterleaved ? frame*channels+channel : frame;
                    UInt32 plane = pcm.format.isInterleaved ? 0 : channel;
                    switch (pcm.format.commonFormat) {
                        case AVAudioPCMFormatFloat32: sample += pcm.floatChannelData[plane][index]; break;
                        case AVAudioPCMFormatFloat64: sample += (float)((double *)pcm.audioBufferList->mBuffers[plane].mData)[index]; break;
                        case AVAudioPCMFormatInt16: sample += pcm.int16ChannelData[plane][index]/32768.f; break;
                        case AVAudioPCMFormatInt32: sample += pcm.int32ChannelData[plane][index]/2147483648.f; break;
                        default: capture->error = SPAppleError(@"Unsupported Apple audio format."); return;
                    }
                }
                capture->samples.push_back(sample/channels);
            }
        }];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:60];
        bool done = false;
        while (generation.load() == expected && deadline.timeIntervalSinceNow > 0) {
            { std::lock_guard<std::mutex> lock(capture->mutex); if (capture->done || capture->error) { done = true; break; } }
            [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
        }
        if (generation.load() != expected) { [synthesizer stopSpeakingAtBoundary:AVSpeechBoundaryImmediate]; return std::make_shared<std::vector<float>>(); }
        if (!done) { [synthesizer stopSpeakingAtBoundary:AVSpeechBoundaryImmediate]; if (error) *error = SPAppleError(@"Apple speech generation timed out."); return nullptr; }
        std::lock_guard<std::mutex> lock(capture->mutex);
        if (capture->error) { if (error) *error = capture->error; return nullptr; }
        auto converted = SPConvertAppleAudio(*capture, error);
        if (!converted || converted->empty()) { if (error && !*error) *error = SPAppleError(@"Apple voice produced no sound."); return nullptr; }
        output->insert(output->end(), converted->begin(), converted->end());
    }
    if (generation.load() != expected) output->clear();
    return output;
#endif
}
