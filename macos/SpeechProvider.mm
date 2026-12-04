#import "SpeechEngine.h"
#import <AudioToolbox/AudioToolbox.h>
#import <os/log.h>
#include <mutex>

@interface SPSynthesisAudioUnit : AVSpeechSynthesisProviderAudioUnit {
    AUAudioUnitBusArray *_outputs;
    AUAudioUnitBusArray *_inputs;
    std::atomic<uint64_t> _generation;
    std::mutex _state;
    std::shared_ptr<std::vector<float>> _audio;
    size_t _position;
}
@end

@implementation SPSynthesisAudioUnit
- (instancetype)initWithComponentDescription:(AudioComponentDescription)description
 options:(AudioComponentInstantiationOptions)options error:(NSError **)error {
    if ((self = [super initWithComponentDescription:description options:options error:error])) {
        AVAudioFormat *format = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32
            sampleRate:SPSampleRate channels:1 interleaved:NO];
        AUAudioUnitBus *bus = [[AUAudioUnitBus alloc] initWithFormat:format error:error];
        if (!bus) return nil;
        _outputs = [[AUAudioUnitBusArray alloc] initWithAudioUnit:self busType:AUAudioUnitBusTypeOutput busses:@[bus]];
        _inputs = [[AUAudioUnitBusArray alloc] initWithAudioUnit:self busType:AUAudioUnitBusTypeInput busses:@[]];
        self.maximumFramesToRender = 4096;
    }
    return self;
}
- (AUAudioUnitBusArray *)outputBusses { return _outputs; }
- (AUAudioUnitBusArray *)inputBusses { return _inputs; }
- (NSArray<AVSpeechSynthesisProviderVoice *> *)speechVoices {
    NSMutableArray *voices = [NSMutableArray new];
    for (NSDictionary *entry in SPVoiceManifest([NSBundle bundleForClass:self.class].resourcePath)) {
        AVSpeechSynthesisProviderVoice *voice = [[AVSpeechSynthesisProviderVoice alloc]
            initWithName:entry[@"name"] identifier:entry[@"identifier"]
            primaryLanguages:@[@"en-US"] supportedLanguages:@[@"en-US"]];
        voice.gender = [entry[@"model"] containsString:@"female"] ? AVSpeechSynthesisVoiceGenderFemale : AVSpeechSynthesisVoiceGenderMale;
        voice.version = @"0.1.0";
        [voices addObject:voice];
    }
    return voices;
}
- (void)synthesizeSpeechRequest:(AVSpeechSynthesisProviderRequest *)speechRequest {
    uint64_t generation = ++_generation;
    { std::lock_guard<std::mutex> lock(_state); _audio.reset(); _position = 0; }
    NSString *resources = [NSBundle bundleForClass:self.class].resourcePath;
    NSString *model;
    for (NSDictionary *entry in SPVoiceManifest(resources)) {
        if ([entry[@"identifier"] isEqual:speechRequest.voice.identifier]) { model = entry[@"model"]; break; }
    }
    NSError *error;
    SPSpeechRequest *request = SPParseSpeech(speechRequest.ssmlRepresentation, &error);
    auto audio = model && request ? SPGenerate(resources, model, request, _generation, generation, &error) : nullptr;
    if (error || !audio) os_log_error(OS_LOG_DEFAULT, "Spoken Players synthesis failed: %{public}@", error.localizedDescription ?: @"Unknown voice");
    if (audio && !audio->empty() && _generation == generation && self.speechSynthesisOutputMetadataBlock) {
        AVSpeechSynthesisMarker *marker = [[AVSpeechSynthesisMarker alloc]
            initWithBookmarkName:[@"SpokenPlayers:" stringByAppendingString:model] atByteSampleOffset:0];
        self.speechSynthesisOutputMetadataBlock(@[marker], speechRequest);
    }
    std::lock_guard<std::mutex> lock(_state);
    if (_generation == generation) { _audio = audio; _position = 0; }
}
- (void)cancelSpeechRequest {
    ++_generation;
    std::lock_guard<std::mutex> lock(_state);
    _audio.reset(); _position = 0;
}
- (AUInternalRenderBlock)internalRenderBlock {
    return ^AUAudioUnitStatus(AudioUnitRenderActionFlags *flags, const AudioTimeStamp *time,
        AVAudioFrameCount count, NSInteger bus, AudioBufferList *output,
        const AURenderEvent *events, AURenderPullInputBlock pull) {
        if (bus != 0 || count > self.maximumFramesToRender) return kAudioUnitErr_TooManyFramesToProcess;
        for (UInt32 i = 0; i < output->mNumberBuffers; ++i) {
            if (!output->mBuffers[i].mData || output->mBuffers[i].mDataByteSize < count*sizeof(float)) return kAudio_ParamError;
            memset(output->mBuffers[i].mData, 0, count*sizeof(float));
        }
        std::unique_lock<std::mutex> lock(self->_state, std::try_to_lock);
        if (!lock.owns_lock()) return kAudioUnitErr_CannotDoInCurrentContext;
        if (!self->_audio || self->_position >= self->_audio->size()) {
            *flags |= kAudioOfflineUnitRenderAction_Complete; return noErr;
        }
        size_t available = std::min<size_t>(count, self->_audio->size()-self->_position);
        memcpy(output->mBuffers[0].mData, self->_audio->data()+self->_position, available*sizeof(float));
        self->_position += available;
        if (self->_position == self->_audio->size()) *flags |= kAudioOfflineUnitRenderAction_Complete;
        return noErr;
    };
}
@end

@interface SPSynthesisFactory : NSObject <AUAudioUnitFactory>
@end
@implementation SPSynthesisFactory
- (void)beginRequestWithExtensionContext:(NSExtensionContext *)context { }
- (AUAudioUnit *)createAudioUnitWithComponentDescription:(AudioComponentDescription)description error:(NSError **)error {
    return [[SPSynthesisAudioUnit alloc] initWithComponentDescription:description options:0 error:error];
}
@end
