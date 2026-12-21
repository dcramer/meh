cmake_minimum_required(VERSION 3.22)
project(meh_jni LANGUAGES C CXX)

if(ANDROID_ABI STREQUAL "arm64-v8a")
    set(triple aarch64-linux-android)
elseif(ANDROID_ABI STREQUAL "x86_64")
    set(triple x86_64-linux-android)
else()
    message(FATAL_ERROR "No Android build for ${ANDROID_ABI}")
endif()

get_filename_component(root "${CMAKE_CURRENT_SOURCE_DIR}/../../../../.." ABSOLUTE)
add_library(meh_phone STATIC IMPORTED)
set_target_properties(meh_phone PROPERTIES
    IMPORTED_LOCATION "${root}/target/android-rust/${triple}/debug/libmeh_phone.a"
    INTERFACE_INCLUDE_DIRECTORIES "${root}/ios/Bridge"
)

add_library(meh_jni SHARED phone.c)
set_target_properties(meh_jni PROPERTIES LINKER_LANGUAGE CXX)
target_link_options(meh_jni PRIVATE "-Wl,--exclude-libs,ALL")
target_link_libraries(meh_jni PRIVATE meh_phone log android)
