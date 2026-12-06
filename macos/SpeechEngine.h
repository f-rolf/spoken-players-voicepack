#pragma once
#import <AVFoundation/AVFoundation.h>
#include <atomic>
#include <memory>
#include <vector>

@interface SPSpeechPart : NSObject
@property(copy) NSString *text;
@property float speed;
@property float pitch;
@property float gain;
@property float silence;
@end

@interface SPSpeechRequest : NSObject
@property NSInteger speaker;
@property(copy) NSArray<SPSpeechPart *> *parts;
@end

SPSpeechRequest *SPParseSpeech(NSString *input, NSError **error);
NSArray<NSDictionary *> *SPVoiceManifest(NSString *resources);
AVSpeechSynthesisVoice *SPAppleVoiceForProfile(NSDictionary *profile);
std::shared_ptr<std::vector<float>> SPGenerate(NSString *resources, NSString *model,
    SPSpeechRequest *request, const std::atomic<uint64_t> &generation, uint64_t expected,
    NSError **error);
std::shared_ptr<std::vector<float>> SPGenerateApple(NSDictionary *profile,
    SPSpeechRequest *request, const std::atomic<uint64_t> &generation, uint64_t expected,
    NSError **error);
bool SPWriteWave(NSString *path, const std::vector<float> &samples, NSError **error);
constexpr double SPSampleRate = 22050;
