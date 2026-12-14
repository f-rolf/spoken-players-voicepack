#import "SpeechEngine.h"
#include <cmath>
#include <cstdio>

static void Check(bool success, const char *description) {
    if (!success) { fprintf(stderr, "FAIL: %s\n", description); exit(1); }
    printf("PASS: %s\n", description);
}
int main() { @autoreleasepool {
    NSError *error;
    SPSpeechRequest *plain = SPParseSpeech(@"{sp:4}Lok'tar ogar!", &error);
    Check(plain.speaker == 4 && [plain.parts[0].text isEqual:@"Lok'tar ogar!"], "speaker code is consumed");
    Check(plain.parts[0].speed == 1 && plain.parts[0].gain == 1, "plain text has neutral prosody");
    SPSpeechRequest *escaped = SPParseSpeech(@"<speak>{sp:3}&lt;pitch middle=\"-2\"&gt;&lt;rate speed=\"1\"&gt;For the Horde!&lt;/rate&gt;&lt;/pitch&gt;</speak>", &error);
    Check(escaped.speaker == 3 && [escaped.parts[0].text isEqual:@"For the Horde!"], "Mac WoW escaped SAPI markup is decoded");
    Check(escaped.parts[0].pitch == -2 && fabs(escaped.parts[0].speed-pow(3,0.1)) < 0.0001, "SAPI prosody is mapped");
    SPSpeechRequest *ssml = SPParseSpeech(@"<speak><prosody rate=\"150%\" pitch=\"+2st\">Hello &amp; goodbye.</prosody><break time=\"50ms\"/></speak>", &error);
    Check([ssml.parts[0].text isEqual:@"Hello & goodbye."] && ssml.parts[0].speed == 1.5 && ssml.parts[0].pitch == 2,
        "SSML prosody and XML entities are preserved");
    Check(fabs(ssml.parts[1].silence-0.05) < 0.00001, "SSML break duration is parsed");
    SPSpeechRequest *split = SPParseSpeech(@"<speak><prosody rate=\"slow\">{sp:2}Hello</prosody> world</speak>", &error);
    Check(split.speaker == 2 && split.parts.count == 2 && split.parts[0].speed == 0.75 && split.parts[1].speed == 1,
        "nested prosody returns to its parent state");
    SPSpeechRequest *punctuation = SPParseSpeech(@"{sp:0}Health < 50% & falling.", &error);
    Check([punctuation.parts[0].text isEqual:@"Health < 50% & falling."], "ordinary chat punctuation is preserved");
    SPSpeechRequest *shapedPunctuation = SPParseSpeech(@"<speak>{sp:2}&lt;pitch middle=\"2\"&gt;&lt;rate speed=\"1\"&gt;Health &amp; mana &lt; 50%.&lt;/rate&gt;&lt;/pitch&gt;</speak>", &error);
    Check(shapedPunctuation != nil && [shapedPunctuation.parts[0].text isEqual:@"Health & mana < 50%."],
        "ordinary punctuation survives shaped chat through Apple's SSML");
    error = nil;
    Check(SPParseSpeech(@"<speak><prosody>broken</speak>", &error) == nil && error != nil, "malformed SSML returns an error");
    puts("All speech parsing checks passed.");
    return 0;
} }
