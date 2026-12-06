#import "SpeechEngine.h"

@protocol SPAppleSpeechServiceAPI
- (void)generateModel:(NSString *)model speaker:(NSInteger)speaker parts:(NSArray<NSDictionary *> *)parts
    reply:(void (^)(NSData *audio, NSError *error))reply;
- (void)cancel;
@end

std::shared_ptr<std::vector<float>> SPGenerateAppleRemote(NSDictionary *profile,
    SPSpeechRequest *request, const std::atomic<uint64_t> &generation, uint64_t expected,
    NSError **error);
