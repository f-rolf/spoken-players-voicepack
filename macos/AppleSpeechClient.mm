#import "AppleSpeechIPC.h"
#include <mutex>

struct AppleReply {
    std::mutex mutex;
    NSData *__strong audio;
    NSError *__strong error;
    bool done = false;
};

std::shared_ptr<std::vector<float>> SPGenerateAppleRemote(NSDictionary *profile,
    SPSpeechRequest *request, const std::atomic<uint64_t> &generation, uint64_t expected, NSError **error) {
    NSXPCConnection *connection = [[NSXPCConnection alloc] initWithServiceName:@"ee.sahnet.spokenplayers.macos.speech.apple"];
    connection.remoteObjectInterface = [NSXPCInterface interfaceWithProtocol:@protocol(SPAppleSpeechServiceAPI)];
    [connection resume];
    auto result = std::make_shared<AppleReply>();
    id<SPAppleSpeechServiceAPI> proxy = [connection remoteObjectProxyWithErrorHandler:^(NSError *failure) {
        std::lock_guard<std::mutex> lock(result->mutex); result->error = failure; result->done = true;
    }];
    NSMutableArray *parts = [NSMutableArray new];
    for (SPSpeechPart *part in request.parts) [parts addObject:@{@"text":part.text ?: @"", @"speed":@(part.speed),
        @"pitch":@(part.pitch), @"gain":@(part.gain), @"silence":@(part.silence)}];
    [proxy generateModel:profile[@"model"] speaker:request.speaker parts:parts reply:^(NSData *audio, NSError *failure) {
        std::lock_guard<std::mutex> lock(result->mutex);
        result->audio = audio; result->error = failure; result->done = true;
    }];
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:65];
    while (generation.load() == expected && deadline.timeIntervalSinceNow > 0) {
        { std::lock_guard<std::mutex> lock(result->mutex); if (result->done) break; }
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
    }
    if (generation.load() != expected) [proxy cancel];
    [connection invalidate];
    auto audio = std::make_shared<std::vector<float>>();
    if (generation.load() != expected) return audio;
    std::lock_guard<std::mutex> lock(result->mutex);
    if (!result->done || result->error || !result->audio.length || result->audio.length % sizeof(float)) {
        if (error) *error = result->error ?: [NSError errorWithDomain:@"SpokenPlayers.AppleIPC" code:1
            userInfo:@{NSLocalizedDescriptionKey:@"The Apple speech helper did not return valid audio."}];
        return nullptr;
    }
    audio->resize(result->audio.length/sizeof(float));
    memcpy(audio->data(), result->audio.bytes, result->audio.length);
    return audio;
}
