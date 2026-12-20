#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct Phone Phone;
typedef void (*MehHear)(void *context, const char *said);

Phone *meh_phone_start(const char *home, MehHear hear, void *context);
void meh_phone_ask(const Phone *phone, const char *asked);
uint16_t meh_phone_raise_fence(const Phone *phone);
void meh_phone_speech(const Phone *phone, const char *asked);
void meh_phone_hear(const Phone *phone, const float *samples, size_t count, uint32_t samples_per_second);
void meh_phone_write(const char *asked, MehHear hear, void *context);
void meh_phone_newline(const char *asked, MehHear hear, void *context);
void meh_phone_list_markers(const char *asked, MehHear hear, void *context);
