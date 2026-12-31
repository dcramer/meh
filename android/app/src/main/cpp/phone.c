#include <android/log.h>
#include <jni.h>
#include <stdlib.h>
#include <string.h>
#include "meh_phone.h"

typedef struct {
    JavaVM *vm;
    jobject receiver;
    jmethodID heard;
    jmethodID see;
} Listener;

static char *text(JNIEnv *env, jbyteArray bytes) {
    if (!bytes) return NULL;
    jsize count = (*env)->GetArrayLength(env, bytes);
    char *string = malloc((size_t)count + 1);
    if (string) {
        (*env)->GetByteArrayRegion(env, bytes, 0, count, (jbyte *)string);
        string[count] = 0;
    }
    return string;
}

static jbyteArray copy(JNIEnv *env, const void *data, size_t count) {
    if (count > INT32_MAX) return NULL;
    jbyteArray bytes = (*env)->NewByteArray(env, (jsize)count);
    if (bytes) (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)count, data);
    return bytes;
}

static void deliver(Listener *listener, const void *data, size_t count, const MehSeen *frame) {
    JavaVM *vm = listener->vm;
    JNIEnv *env;
    jint state = (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6);
    if (state == JNI_EDETACHED) {
        if ((*vm)->AttachCurrentThread(vm, &env, NULL) != JNI_OK) return;
    } else if (state != JNI_OK) {
        return;
    }

    jbyteArray bytes = copy(env, data, count);
    if (bytes) {
        if (frame) {
            (*env)->CallVoidMethod(env, listener->receiver, listener->see,
                (jlong)frame->watching, bytes, frame->is_video, frame->is_whole,
                (jint)frame->width, (jint)frame->height);
        } else {
            (*env)->CallVoidMethod(env, listener->receiver, listener->heard, bytes);
        }
        (*env)->DeleteLocalRef(env, bytes);
    }
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionDescribe(env);
        (*env)->ExceptionClear(env);
    }
    if (state == JNI_EDETACHED) {
        (*vm)->DetachCurrentThread(vm);
    }
}

static void heard(void *context, const char *said) {
    deliver(context, said, strlen(said), NULL);
}

static void see(void *context, const MehSeen *seen) {
    deliver(context, seen->bytes, seen->count, seen);
}

JNIEXPORT jlong JNICALL Java_tools_meh_phone_Native_open(
    JNIEnv *env, jobject self, jobject context, jbyteArray home, jobject receiver
) {
    if (!meh_phone_init_android(env, context)) {
        __android_log_print(ANDROID_LOG_ERROR, "meh", "failed to initialize Android TLS verifier");
    }
    jclass type = (*env)->GetObjectClass(env, receiver);
    if (!type) return 0;
    jmethodID message = (*env)->GetMethodID(env, type, "heard", "([B)V");
    if (!message) return 0;
    jmethodID frame = (*env)->GetMethodID(env, type, "see", "(J[BZZII)V");
    if (!frame) return 0;
    JavaVM *vm;
    if ((*env)->GetJavaVM(env, &vm) != JNI_OK) return 0;

    Listener *listener = malloc(sizeof *listener);
    if (!listener) return 0;
    *listener = (Listener){vm, (*env)->NewGlobalRef(env, receiver), message, frame};
    if (!listener->receiver) {
        free(listener);
        return 0;
    }
    char *path = text(env, home);
    Phone *phone = meh_phone_start(path, heard, see, listener);
    free(path);
    if (!phone) {
        (*env)->DeleteGlobalRef(env, listener->receiver);
        free(listener);
    }
    return (jlong)phone;
}

JNIEXPORT jint JNICALL Java_tools_meh_phone_Native_raiseFence(JNIEnv *env, jobject self, jlong phone) {
    return meh_phone_raise_fence((Phone *)phone);
}

JNIEXPORT jint JNICALL Java_tools_meh_phone_Native_fence(JNIEnv *env, jobject self, jlong phone) {
    return meh_phone_fence((Phone *)phone);
}

JNIEXPORT void JNICALL Java_tools_meh_phone_Native_send(
    JNIEnv *env, jobject self, jlong phone, jbyteArray json
) {
    char *asked = text(env, json);
    if (!asked) return;
    meh_phone_ask((Phone *)phone, asked);
    free(asked);
}

JNIEXPORT void JNICALL Java_tools_meh_phone_Native_dictate(
    JNIEnv *env, jobject self, jlong phone, jbyteArray json
) {
    char *asked = text(env, json);
    if (!asked) return;
    meh_phone_speech((Phone *)phone, asked);
    free(asked);
}

JNIEXPORT void JNICALL Java_tools_meh_phone_Native_hear(
    JNIEnv *env, jobject self, jlong phone, jfloatArray samples, jint rate
) {
    if (!samples) return;
    jsize count = (*env)->GetArrayLength(env, samples);
    jfloat *values = (*env)->GetFloatArrayElements(env, samples, NULL);
    if (!values) return;
    meh_phone_hear((Phone *)phone, values, count, rate);
    (*env)->ReleaseFloatArrayElements(env, samples, values, JNI_ABORT);
}

typedef struct {
    JNIEnv *env;
    jbyteArray bytes;
} Reply;

static void answer(void *context, const char *said) {
    Reply *reply = context;
    reply->bytes = copy(reply->env, said, strlen(said));
}

static jbyteArray ask(JNIEnv *env, jbyteArray bytes, void (*call)(const char *, MehHear, void *)) {
    char *asked = text(env, bytes);
    if (!asked) return NULL;
    Reply reply = {env, NULL};
    call(asked, answer, &reply);
    free(asked);
    return reply.bytes;
}

JNIEXPORT jbyteArray JNICALL Java_tools_meh_phone_Native_seen(
    JNIEnv *env, jobject self, jlong phone, jbyteArray json
) {
    char *asked = text(env, json);
    if (!asked) return NULL;
    Reply reply = {env, NULL};
    meh_phone_glass((Phone *)phone, asked, answer, &reply);
    free(asked);
    return reply.bytes;
}

JNIEXPORT jbyteArray JNICALL Java_tools_meh_phone_Native_written(
    JNIEnv *env, jobject self, jlong phone, jbyteArray json
) {
    char *asked = text(env, json);
    if (!asked) return NULL;
    Reply reply = {env, NULL};
    meh_phone_write((Phone *)phone, asked, answer, &reply);
    free(asked);
    return reply.bytes;
}

JNIEXPORT jbyteArray JNICALL Java_tools_meh_phone_Native_edit(JNIEnv *env, jobject self, jbyteArray json) {
    return ask(env, json, meh_phone_newline);
}

JNIEXPORT jbyteArray JNICALL Java_tools_meh_phone_Native_markers(JNIEnv *env, jobject self, jbyteArray words) {
    return ask(env, words, meh_phone_list_markers);
}

JNIEXPORT jbyteArray JNICALL Java_tools_meh_phone_Native_credited(JNIEnv *env, jobject self, jbyteArray json) {
    return ask(env, json, meh_phone_credits);
}
