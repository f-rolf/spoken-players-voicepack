#import "SpeechEngine.h"
#ifdef SP_ENABLE_ONNX
#include "c-api.h"
#endif
#include <algorithm>
#include <cmath>
#include <map>
#include <mutex>

@implementation SPSpeechPart
@end
@implementation SPSpeechRequest
@end

static NSError *SPError(NSString *message) {
    return [NSError errorWithDomain:@"SpokenPlayers" code:1
        userInfo:@{NSLocalizedDescriptionKey:message}];
}

@interface SPXMLParser : NSObject <NSXMLParserDelegate>
@property NSMutableArray<SPSpeechPart *> *parts;
@property NSMutableArray<NSDictionary *> *stack;
@end

static float SPNumber(NSString *value, float fallback) {
    if (!value) return fallback;
    NSScanner *scanner = [NSScanner scannerWithString:value];
    float number;
    return [scanner scanFloat:&number] && scanner.isAtEnd && std::isfinite(number) ? number : fallback;
}

@implementation SPXMLParser
- (instancetype)init {
    if ((self = [super init])) {
        _parts = [NSMutableArray new];
        _stack = [NSMutableArray arrayWithObject:@{@"speed":@1, @"pitch":@0, @"gain":@1}];
    }
    return self;
}
- (void)parser:(NSXMLParser *)parser didStartElement:(NSString *)name
 namespaceURI:(NSString *)uri qualifiedName:(NSString *)qualified attributes:(NSDictionary *)attrs {
    NSMutableDictionary *state = [_stack.lastObject mutableCopy];
    if ([name isEqual:@"rate"]) {
        state[@"speed"] = @([state[@"speed"] floatValue] * powf(3, std::clamp(SPNumber(attrs[@"speed"], 0), -10.f, 10.f) / 10));
    } else if ([name isEqual:@"pitch"]) {
        state[@"pitch"] = @([state[@"pitch"] floatValue] + SPNumber(attrs[@"middle"], 0));
    } else if ([name isEqual:@"prosody"]) {
        NSString *rate = attrs[@"rate"], *pitch = attrs[@"pitch"], *volume = attrs[@"volume"];
        NSDictionary *rates = @{@"x-slow":@0.5, @"slow":@0.75, @"medium":@1, @"fast":@1.25, @"x-fast":@1.5};
        float factor = rates[rate] ? [rates[rate] floatValue] :
            ([rate hasSuffix:@"%"] ? SPNumber([rate substringToIndex:rate.length-1], 100) / 100 : SPNumber(rate, 1));
        state[@"speed"] = @([state[@"speed"] floatValue] * std::clamp(factor, 0.1f, 4.f));
        if ([pitch hasSuffix:@"st"]) state[@"pitch"] = @([state[@"pitch"] floatValue] + SPNumber([pitch substringToIndex:pitch.length-2], 0));
        else if ([pitch hasSuffix:@"%"]) {
            float ratio = 1 + SPNumber([pitch substringToIndex:pitch.length-1], 0) / 100;
            if (ratio > 0) state[@"pitch"] = @([state[@"pitch"] floatValue] + 12 * log2f(ratio));
        }
        if ([volume isEqual:@"silent"]) state[@"gain"] = @0;
        else if ([volume hasSuffix:@"dB"]) state[@"gain"] = @(std::clamp(powf(10, SPNumber([volume substringToIndex:volume.length-2], 0)/20), 0.f, 4.f));
    } else if ([name isEqual:@"break"]) {
        NSString *time = attrs[@"time"];
        float seconds = [time hasSuffix:@"ms"] ? SPNumber([time substringToIndex:time.length-2], 0)/1000 :
            ([time hasSuffix:@"s"] ? SPNumber([time substringToIndex:time.length-1], 0) : 0.2);
        SPSpeechPart *part = [SPSpeechPart new]; part.silence = std::clamp(seconds, 0.f, 10.f);
        [_parts addObject:part];
    }
    [_stack addObject:state];
}
- (void)parser:(NSXMLParser *)parser didEndElement:(NSString *)name
 namespaceURI:(NSString *)uri qualifiedName:(NSString *)qualified {
    if (_stack.count > 1) [_stack removeLastObject];
    if ([name isEqual:@"s"] || [name isEqual:@"p"]) [self parser:parser foundCharacters:@" "];
}
- (void)parser:(NSXMLParser *)parser foundCharacters:(NSString *)text {
    NSDictionary *state = _stack.lastObject;
    SPSpeechPart *part = [SPSpeechPart new];
    part.text = text; part.speed = [state[@"speed"] floatValue];
    part.pitch = [state[@"pitch"] floatValue]; part.gain = [state[@"gain"] floatValue];
    SPSpeechPart *last = _parts.lastObject;
    if (last.text && last.speed == part.speed && last.pitch == part.pitch && last.gain == part.gain) {
        last.text = [last.text stringByAppendingString:text];
    } else [_parts addObject:part];
}
@end

static NSArray<SPSpeechPart *> *SPParseXML(NSString *xml, NSError **error) {
    NSXMLParser *parser = [[NSXMLParser alloc] initWithData:[xml dataUsingEncoding:NSUTF8StringEncoding]];
    parser.shouldResolveExternalEntities = NO;
    SPXMLParser *delegate = [SPXMLParser new]; parser.delegate = delegate;
    if (![parser parse]) { if (error) *error = parser.parserError; return nil; }
    return delegate.parts;
}

static NSString *SPXMLText(NSString *text) {
    return [[[text stringByReplacingOccurrencesOfString:@"&" withString:@"&amp;"]
        stringByReplacingOccurrencesOfString:@"<" withString:@"&lt;"]
        stringByReplacingOccurrencesOfString:@">" withString:@"&gt;"];
}

static NSString *SPAddonMarkupXML(NSString *text) {
    NSRegularExpression *tags = [NSRegularExpression regularExpressionWithPattern:
        @"<(?:pitch\\s+middle|rate\\s+speed)\\s*=\\s*[\"'][-+]?[0-9]+[\"']\\s*>|</(?:pitch|rate)\\s*>"
        options:0 error:nil];
    NSMutableString *xml = [NSMutableString stringWithString:@"<speak>"];
    NSUInteger position = 0;
    for (NSTextCheckingResult *tag in [tags matchesInString:text options:0 range:NSMakeRange(0, text.length)]) {
        NSString *literal = [text substringWithRange:NSMakeRange(position, tag.range.location-position)];
        [xml appendString:SPXMLText(literal)]; [xml appendString:[text substringWithRange:tag.range]];
        position = NSMaxRange(tag.range);
    }
    NSString *tail = [text substringFromIndex:position];
    [xml appendString:SPXMLText(tail)];
    [xml appendString:@"</speak>"];
    return xml;
}

SPSpeechRequest *SPParseSpeech(NSString *input, NSError **error) {
    SPSpeechRequest *request = [SPSpeechRequest new];
    NSString *trimmed = [input stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    NSArray<SPSpeechPart *> *outer;
    if ([trimmed hasPrefix:@"<speak"] || [trimmed hasPrefix:@"<?xml"]) {
        outer = SPParseXML(input, error);
        if (!outer) return nil;
    } else {
        SPSpeechPart *part = [SPSpeechPart new]; part.text = input;
        part.speed = 1; part.gain = 1; outer = @[part];
    }
    NSMutableArray *result = [NSMutableArray new];
    BOOL first = YES;
    for (SPSpeechPart *part in outer) {
        if (!part.text) { [result addObject:part]; continue; }
        NSString *text = part.text;
        if (first && [text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length) {
            first = NO;
            NSRegularExpression *prefix = [NSRegularExpression regularExpressionWithPattern:@"^\\s*\\{sp:([0-9]+)\\}\\s*" options:0 error:nil];
            NSTextCheckingResult *match = [prefix firstMatchInString:text options:0 range:NSMakeRange(0, text.length)];
            if (match) {
                request.speaker = [[text substringWithRange:[match rangeAtIndex:1]] integerValue];
                text = [text substringFromIndex:match.range.length];
            }
        }
        // Mac WoW uses speechUtteranceWithString:; the addon's SAPI tags are escaped inside Apple's SSML.
        if ([text containsString:@"<pitch "] || [text containsString:@"<rate "]) {
            NSArray *inner = SPParseXML(SPAddonMarkupXML(text), error);
            if (!inner) return nil;
            for (SPSpeechPart *run in inner) {
                run.speed *= part.speed; run.pitch += part.pitch; run.gain *= part.gain;
                [result addObject:run];
            }
        } else { part.text = text; [result addObject:part]; }
    }
    request.parts = result;
    return request;
}

NSArray<NSDictionary *> *SPVoiceManifest(NSString *resources) {
    NSData *data = [NSData dataWithContentsOfFile:[resources stringByAppendingPathComponent:@"voices.json"]];
    id manifest = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
    return [manifest isKindOfClass:NSArray.class] ? manifest : @[];
}

#ifdef SP_ENABLE_ONNX
struct Model {
    const SherpaOnnxOfflineTts *tts = nullptr;
    uint64_t used = 0;
    ~Model() { if (tts) SherpaOnnxDestroyOfflineTts(tts); }
};
#endif

std::shared_ptr<std::vector<float>> SPGenerate(NSString *resources, NSString *model,
    SPSpeechRequest *request, const std::atomic<uint64_t> &generation, uint64_t expected, NSError **error) {
    NSDictionary *voiceProfile;
    for (NSDictionary *profile in SPVoiceManifest(resources)) {
        if ([profile[@"model"] isEqual:model]) {
            voiceProfile = profile;
            if ([profile[@"backend"] isEqual:@"apple"]) return SPGenerateApple(profile, request, generation, expected, error);
            break;
        }
    }
#ifdef SP_ENABLE_ONNX
    auto output = std::make_shared<std::vector<float>>();
    // espeak and the models are shared across AU instances. Inference stays off the render thread.
    // Keep the cache alive until process exit, as the Windows DLL does. ONNX Runtime
    // globals can be torn down before C++ static model destructors run.
    static auto &synthesis = *new std::mutex;
    static auto &cache = *new std::map<std::string, std::unique_ptr<Model>>;
    static uint64_t clock = 0;
    std::lock_guard<std::mutex> lock(synthesis);
    if (generation.load() != expected) return output;
    NSString *folder = [[resources stringByAppendingPathComponent:@"voices"] stringByAppendingPathComponent:model];
    std::string key(folder.fileSystemRepresentation);
    auto &entry = cache[key];
    if (!entry) {
        NSData *data = [NSData dataWithContentsOfFile:[folder stringByAppendingPathComponent:@"voice.json"]];
        NSDictionary *info = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
        NSDictionary *inference = info[@"inference"];
        SherpaOnnxOfflineTtsConfig config = {};
        config.model.vits.model = [folder stringByAppendingPathComponent:@"model.onnx"].fileSystemRepresentation;
        config.model.vits.tokens = [folder stringByAppendingPathComponent:@"tokens.txt"].fileSystemRepresentation;
        config.model.vits.data_dir = [resources stringByAppendingPathComponent:@"espeak-ng-data"].fileSystemRepresentation;
        config.model.vits.noise_scale = inference[@"noise_scale"] ? [inference[@"noise_scale"] floatValue] : 0.6;
        config.model.vits.noise_scale_w = inference[@"noise_w"] ? [inference[@"noise_w"] floatValue] : 0.65;
        config.model.vits.length_scale = inference[@"length_scale"] ? [inference[@"length_scale"] floatValue] : 1;
        config.model.provider = "cpu"; config.model.num_threads = 2;
        config.max_num_sentences = 1; config.silence_scale = 0.2;
        entry = std::make_unique<Model>(); entry->tts = SherpaOnnxCreateOfflineTts(&config);
        if (!entry->tts || SherpaOnnxOfflineTtsSampleRate(entry->tts) != SPSampleRate) {
            cache.erase(key); if (error) *error = SPError(@"Could not load a 22050 Hz voice model."); return nullptr;
        }
    }
    entry->used = ++clock;
    const size_t limit = std::clamp<size_t>(NSProcessInfo.processInfo.physicalMemory / 10 / (110 * 1024 * 1024), 2, 48);
    while (cache.size() > limit) {
        auto oldest = cache.end();
        for (auto it = cache.begin(); it != cache.end(); ++it) {
            if (it->first != key && (oldest == cache.end() || it->second->used < oldest->second->used)) oldest = it;
        }
        if (oldest == cache.end()) break;
        cache.erase(oldest);
    }
    NSInteger selected = voiceProfile[@"sourceSpeaker"] ? [voiceProfile[@"sourceSpeaker"] integerValue] : request.speaker;
    int speaker = selected >= 0 && selected < SherpaOnnxOfflineTtsNumSpeakers(entry->tts) ? (int)selected : 0;
    struct Context { const std::atomic<uint64_t> *generation; uint64_t expected; } context{&generation, expected};
    for (SPSpeechPart *part in request.parts) {
        if (generation.load() != expected) return std::make_shared<std::vector<float>>();
        if (part.silence > 0) { output->insert(output->end(), (size_t)(part.silence*SPSampleRate), 0); continue; }
        if (![part.text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length) continue;
        float shift = powf(2, std::clamp(part.pitch, -6.f, 6.f)/12);
        SherpaOnnxGenerationConfig config = {};
        config.sid = speaker; config.speed = std::clamp(part.speed, 0.4f, 2.5f)/shift; config.silence_scale = 0.2;
        auto audio = SherpaOnnxOfflineTtsGenerateWithConfig(entry->tts, part.text.UTF8String, &config,
            [](const float *, int32_t, float, void *arg) -> int32_t {
                auto *ctx = static_cast<Context *>(arg); return ctx->generation->load() == ctx->expected;
            }, &context);
        if (!audio) { if (error) *error = SPError(@"Speech generation failed."); return nullptr; }
        if (generation.load() == expected && audio->n > 0) {
            size_t count = (size_t)(audio->n / shift);
            for (size_t i = 0; i < count; ++i) {
                double position = i*shift;
                size_t at = std::min<size_t>(position, audio->n-1), next = std::min<size_t>(at+1, audio->n-1);
                float sample = audio->samples[at] + (audio->samples[next]-audio->samples[at])*(position-at);
                output->push_back(std::clamp(sample*part.gain, -1.f, 1.f));
            }
        }
        SherpaOnnxDestroyOfflineTtsGeneratedAudio(audio);
    }
    if (generation.load() != expected) output->clear();
    return output;
#else
    if (error) *error = SPError(@"This voice profile is unavailable in the Apple voice build.");
    return nullptr;
#endif
}

bool SPWriteWave(NSString *path, const std::vector<float> &samples, NSError **error) {
    AVAudioFormat *format = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatFloat32
        sampleRate:SPSampleRate channels:1 interleaved:NO];
    AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc] initWithPCMFormat:format frameCapacity:(AVAudioFrameCount)samples.size()];
    buffer.frameLength = (AVAudioFrameCount)samples.size();
    memcpy(buffer.floatChannelData[0], samples.data(), samples.size()*sizeof(float));
    AVAudioFile *file = [[AVAudioFile alloc] initForWriting:[NSURL fileURLWithPath:path] settings:format.settings error:error];
    return file && [file writeFromBuffer:buffer error:error];
}
