#pragma once

#include <stdint.h>

typedef struct Phone Phone;
typedef void (*MehHear)(void *context, const char *said);

Phone *meh_phone_start(const char *home, MehHear hear, void *context);
void meh_phone_ask(const Phone *phone, const char *asked);
uint16_t meh_phone_raise_fence(const Phone *phone);
