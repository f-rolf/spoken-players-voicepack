#import "AppleSpeechIPC.h"
#include <cmath>

@interface SPAppleSpeechService : NSObject <SPAppleSpeechServiceAPI> {
    std::atomic<uint64_t> _generation;
}
@end
@implementation SPAppleSpeechService
- (void)cancel { ++_generation; }
- (void)generateModel:(NSString *)model speaker:(NSInteger)speaker parts:(NSArray<NSDictionary *> *)parts
 reply:(void (^)(NSData *, NSError *))reply {
    uint64_t generation = ++_generation;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool {
        NSDictionary *profile;
        for (NSDictionary *entry in SPVoiceManifest(NSBundle.mainBundle.resourcePath)) {
            if ([entry[@"model"] isEqual:model] && [entry[@"backend"] isEqual:@"apple"]) { profile = entry; break; }
        }
        NSError *invalid = [NSError errorWithDomain:@"SpokenPlayers.AppleIPC" code:2
            userInfo:@{NSLocalizedDescriptionKey:@"Invalid voice or speech request."}];
        if (!profile || ![parts isKindOfClass:NSArray.class]) { reply(nil, invalid); return; }
        NSMutableArray *runs = [NSMutableArray new];
        for (id part in parts) {
            if (![part isKindOfClass:NSDictionary.class] || ![part[@"text"] isKindOfClass:NSString.class]) { reply(nil, invalid); return; }
            for (NSString *key in @[@"speed", @"pitch", @"gain", @"silence"]) {
                if (![part[key] isKindOfClass:NSNumber.class] || !std::isfinite([part[key] doubleValue])) { reply(nil, invalid); return; }
            }
            SPSpeechPart *run = [SPSpeechPart new]; run.text = part[@"text"];
            run.speed = [part[@"speed"] floatValue]; run.pitch = [part[@"pitch"] floatValue];
            run.gain = [part[@"gain"] floatValue]; run.silence = [part[@"silence"] floatValue];
            if (run.silence < 0 || run.silence > 10) { reply(nil, invalid); return; }
            [runs addObject:run];
        }
        SPSpeechRequest *request = [SPSpeechRequest new]; request.speaker = speaker; request.parts = runs;
        NSError *error;
        auto audio = SPGenerateApple(profile, request, self->_generation, generation, &error);
        if (!audio || error) { reply(nil, error ?: invalid); return; }
        reply([NSData dataWithBytes:audio->data() length:audio->size()*sizeof(float)], nil);
    } });
}
@end

@interface SPAppleListener : NSObject <NSXPCListenerDelegate>
@end
@implementation SPAppleListener
- (BOOL)listener:(NSXPCListener *)listener shouldAcceptNewConnection:(NSXPCConnection *)connection {
    SPAppleSpeechService *service = [SPAppleSpeechService new];
    connection.exportedInterface = [NSXPCInterface interfaceWithProtocol:@protocol(SPAppleSpeechServiceAPI)];
    connection.exportedObject = service;
    connection.invalidationHandler = ^{ [service cancel]; };
    [connection resume]; return YES;
}
@end

int main(void) { @autoreleasepool {
    SPAppleListener *delegate = [SPAppleListener new];
    NSXPCListener *listener = NSXPCListener.serviceListener; listener.delegate = delegate;
    [listener resume]; return 0;
} }
