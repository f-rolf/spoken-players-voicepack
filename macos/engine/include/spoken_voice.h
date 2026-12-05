// Spoken Players' speech engine for macOS (macos/engine): the C functions the voices' extension calls.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Where the voices are (root: its "voices" and "espeak-ng-data" folders), the log's folder (NULL: no
// log) and the Mac's RAM in MB. Only the first call counts.
void spv_init(const char *root, const char *log_dir, uint64_t ram_mb);

// The voices installed, one a line: "<model>\t<name>\t<1 male|2 female>\n". Writes them to buffer
// (NUL-terminated) when it holds more than the returned length, which it always returns.
size_t spv_voices(char *buffer, size_t size);

// Gets mono float samples at spv_sample_rate(), or none (count 0) to ask whether to go on; returns
// false to stop.
typedef bool (*spv_write)(void *context, const float *samples, size_t count);

// Says ssml (an AVSpeechSynthesisProviderRequest's) with the voice of model, the audio to write as it
// is made, on this thread. 0: spoken (or stopped, or a line not to be said); 1: no such voice;
// 2: bad arguments; 3: the engine failed.
int32_t spv_speak(const char *model, const char *ssml, spv_write write, void *context);

// Loads model now if it is not loaded yet. True when it is loaded.
bool spv_load(const char *model);

// The rate of the audio spv_speak writes: 22,050 Hz.
uint32_t spv_sample_rate(void);
