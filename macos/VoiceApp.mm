#import <Cocoa/Cocoa.h>
#import <AVFoundation/AVFoundation.h>

@interface SPApp : NSObject <NSApplicationDelegate>
@property NSWindow *window;
@property NSTextField *status;
@property NSTextField *text;
@property NSPopUpButton *voices;
@property AVSpeechSynthesizer *speech;
@property BOOL appleBackend;
@end

@implementation SPApp
- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    self.appleBackend = [[NSBundle.mainBundle objectForInfoDictionaryKey:@"SPVoiceBackend"] isEqual:@"apple"];
    self.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,640,330)
        styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable
        backing:NSBackingStoreBuffered defer:NO];
    self.window.title = @"Spoken Players — Native Mac Voices";
    NSView *view = self.window.contentView;
    NSTextField *title = [NSTextField labelWithString:@"Spoken Players for macOS"];
    title.font = [NSFont boldSystemFontOfSize:24]; title.frame = NSMakeRect(24,275,590,35); [view addSubview:title];
    NSTextField *help = [NSTextField wrappingLabelWithString:self.appleBackend ?
        @"Race voices made from Apple's system voices, with a different pitch and pace for each body type. Refresh voices, wait up to 30 seconds, then restart WoW and type /sp." :
        @"Original neural character voices, one for each race and body type. They run locally on this Mac. Refresh voices, wait up to 30 seconds, then restart WoW and type /sp."];
    help.frame = NSMakeRect(24,200,590,65); [view addSubview:help];
    self.voices = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(24,159,590,28) pullsDown:NO]; [view addSubview:self.voices];
    self.text = [[NSTextField alloc] initWithFrame:NSMakeRect(24,116,590,28)];
    self.text.stringValue = @"Welcome to Azeroth. The native Mac voices are ready."; [view addSubview:self.text];
    NSButton *refresh = [NSButton buttonWithTitle:@"Refresh voices" target:self action:@selector(refresh:)];
    refresh.frame = NSMakeRect(24,66,160,32); [view addSubview:refresh];
    NSButton *test = [NSButton buttonWithTitle:@"Speak test" target:self action:@selector(test:)];
    test.frame = NSMakeRect(194,66,140,32); [view addSubview:test];
    NSButton *stop = [NSButton buttonWithTitle:@"Stop" target:self action:@selector(stop:)];
    stop.frame = NSMakeRect(344,66,100,32); [view addSubview:stop];
    NSButton *appleSettings = [NSButton buttonWithTitle:@"Apple voices…" target:self action:@selector(appleSettings:)];
    appleSettings.frame = NSMakeRect(454,66,160,32); [view addSubview:appleSettings];
    appleSettings.hidden = !self.appleBackend;
    self.status = [NSTextField wrappingLabelWithString:@""]; self.status.frame = NSMakeRect(24,15,590,42); [view addSubview:self.status];
    self.speech = [AVSpeechSynthesizer new];
    [self.window center]; [self.window makeKeyAndOrderFront:nil]; [NSApp activateIgnoringOtherApps:YES];
    [self refresh:nil];
}
- (void)updateList {
    [self.voices removeAllItems];
    for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices) {
        if (![voice.name hasPrefix:@"Spoken Players "]) continue;
        [self.voices addItemWithTitle:voice.name]; self.voices.lastItem.representedObject = voice;
    }
    self.status.stringValue = self.voices.numberOfItems ?
        [NSString stringWithFormat:self.appleBackend ?
            @"Race voice presets available: %ld. Enhanced Apple voices are used automatically when installed." :
            @"Neural voice presets available: %ld. Test a character voice here, then in WoW.", (long)self.voices.numberOfItems] :
        @"Waiting for macOS to register the speech extension. If this persists, check the installation guide.";
}
- (void)refresh:(id)sender {
    [AVSpeechSynthesisProviderVoice updateSpeechVoices]; [self updateList];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3*NSEC_PER_SEC), dispatch_get_main_queue(), ^{ [self updateList]; });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 30*NSEC_PER_SEC), dispatch_get_main_queue(), ^{ [self updateList]; });
}
- (void)test:(id)sender {
    AVSpeechSynthesisVoice *voice = self.voices.selectedItem.representedObject;
    if (!voice) { self.status.stringValue = @"No Spoken Players voice is registered yet. Refresh voices first."; return; }
    [self.speech stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:self.text.stringValue];
    utterance.voice = voice; [self.speech speakUtterance:utterance];
}
- (void)stop:(id)sender { [self.speech stopSpeakingAtBoundary:AVSpeechBoundaryImmediate]; }
- (void)appleSettings:(id)sender {
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.universalaccess?SpokenContent"]];
}
- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication *)application { return YES; }
@end

int main(int argc, const char **argv) { @autoreleasepool {
    NSApplication *application = NSApplication.sharedApplication;
    [application setActivationPolicy:NSApplicationActivationPolicyRegular];
    SPApp *delegate = [SPApp new]; application.delegate = delegate; [application run];
    return 0;
} }
