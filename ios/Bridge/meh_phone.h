#pragma once

typedef struct Phone Phone;
typedef void (*MehHear)(void *context, const char *said);

Phone *meh_phone_start(const char *home, MehHear hear, void *context);
void meh_phone_ask(const Phone *phone, const char *asked);
