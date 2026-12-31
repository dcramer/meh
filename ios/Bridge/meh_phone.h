#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct Phone Phone;
typedef void (*MehHear)(void *context, const char *said);

typedef struct {
    uint64_t watching;
    const uint8_t *bytes;
    size_t count;
    bool is_video;
    bool is_whole;
    uint32_t width;
    uint32_t height;
} MehSeen;

typedef void (*MehSee)(void *context, const MehSeen *seen);

#ifdef __ANDROID__
bool meh_phone_init_android(void *env, void *context);
#endif
Phone *meh_phone_start(const char *home, MehHear hear, MehSee see, void *context);
void meh_phone_ask(const Phone *phone, const char *asked);
uint16_t meh_phone_raise_fence(const Phone *phone);
uint16_t meh_phone_fence(const Phone *phone);
void meh_phone_speech(const Phone *phone, const char *asked);
void meh_phone_hear(const Phone *phone, const float *samples, size_t count, uint32_t samples_per_second);
void meh_phone_glass(const Phone *phone, const char *asked, MehHear hear, void *context);
void meh_phone_write(const Phone *phone, const char *asked, MehHear hear, void *context);
void meh_phone_newline(const char *asked, MehHear hear, void *context);
void meh_phone_list_markers(const char *asked, MehHear hear, void *context);
void meh_phone_credits(const char *asked, MehHear hear, void *context);
