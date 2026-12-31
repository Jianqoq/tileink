#pragma once
#include <cstddef>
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
    uintptr_t getProc;
};

struct Camera {
    float view[16], projection[16], jitter[2];
};

// ABI 5 appends a per-frame snapshot to the ABI 3/4 prefix.
// The fields below use Tileink units and enum values.
struct NrdCommonOptions {
    float range;
    float disocclusion;
    float alternate_disocclusion;
    float strand_thickness;
    float frame_time_ms;
    float split_screen;
    uint32_t strand_class;
    uint32_t attached_class;
    uint32_t alternate_class;
};

struct SigmaOptions {
    float plane_sensitivity;
    uint32_t stabilization_frames;
};

struct RelaxOptions {
    uint32_t history_frames;
    uint32_t fast_frames;
    uint32_t repair_frames;
    uint32_t repair_stride;
    uint32_t alternate_stride;
    float normal_power;
    float clamp_sigma;
    float prepass_radius;
    float min_hit_weight;
    uint32_t variance_frames;
    float luminance_scale;
    float lobe_fraction;
    uint32_t iterations;
    float min_luminance_weight;
    float depth_threshold;
    float acceleration;
    float spatial_sigma;
    float temporal_sigma;
    float reset_amount;
    uint32_t material_floor;
    uint8_t anti_firefly;
};

struct ReblurOptions {
    float distance_base;
    float distance_depth;
    float distance_gloss;
    float lag_sigma;
    float lag_sensitivity;
    float responsive_roughness;
    uint32_t responsive_frames;
    float convergence_scale;
    float convergence_bias;
    float convergence_fraction;
    uint32_t history_frames;
    uint32_t fast_frames;
    uint32_t stabilization_frames;
    uint32_t repair_frames;
    uint32_t repair_stride;
    uint32_t alternate_stride;
    float clamp_sigma;
    float prepass_radius;
    float min_hit_weight;
    float min_radius;
    float max_radius;
    float lobe_fraction;
    float roughness_fraction;
    float plane_sensitivity;
    float outlier_scale;
    uint32_t material_floor;
    uint32_t reconstruction;
    uint8_t anti_firefly;
    uint8_t motion_only;
};

struct FilterOptions {
    NrdCommonOptions common;
    SigmaOptions sigma;
    RelaxOptions relax;
    ReblurOptions reblur;
};

struct Frame {
    Camera current, previous;
    float sun[3];
    uint32_t index;
    FilterOptions filters;
    uint32_t checkerboard_phase;
};

static_assert(offsetof(Frame, filters) == 288);
static_assert(sizeof(FilterOptions) == 240);
static_assert(offsetof(Frame, checkerboard_phase) == 528);
static_assert(offsetof(FilterOptions, sigma) == 36);
static_assert(offsetof(FilterOptions, relax) == 44);
static_assert(offsetof(FilterOptions, reblur) == 128);
static_assert(offsetof(ReblurOptions, motion_only) == 109);

enum Image : uint32_t { Motion, Normal, Depth, Signal, Filtered, ImageCount };
// ABI 6 adds diffuse REBLUR. ABI 7 adds the packed checkerboard variant.
enum class SignalType : uint32_t {
    Penumbra = 1, Specular = 2, DiffuseRelax = 3, DiffuseReblur = 4, DiffuseCheckerboard = 5
};
