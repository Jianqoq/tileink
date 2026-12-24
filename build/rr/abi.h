#pragma once
#include <cstdint>

#ifdef _WIN32
#define TK_API extern "C" __declspec(dllexport)
#else
#define TK_API extern "C" __attribute__((visibility("default")))
#endif

// All handles are borrowed from Tileink's logical device and queue.
struct Device {
    uintptr_t device, queue, instance, physical;
    uint32_t family, minor;
};

struct Camera {
    float view[16], projection[16], jitter[2];
};

struct Frame {
    Camera current, previous;
    uint32_t index;
};
