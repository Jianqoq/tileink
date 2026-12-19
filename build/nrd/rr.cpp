// DLSS Super Resolution and Ray Reconstruction. Each logical device owns
// one NGX initialization. Each viewport has private history and parameters.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d12.h>
#include <vulkan/vulkan.h>
#include <nvsdk_ngx_helpers_d3d.h>
#include <nvsdk_ngx_helpers_dlssd_d3d.h>
#include <nvsdk_ngx_helpers_vk.h>
#include <nvsdk_ngx_helpers_dlssd_vk.h>
#include "abi.h"
#include <cstdio>
#include <filesystem>
#include <memory>
#include <mutex>
#include <stdexcept>

extern "C" IMAGE_DOS_HEADER __ImageBase;

namespace {
std::mutex lock;
constexpr char project[] = "23ebb089-0ebb-4298-9f5d-5952994c73f0";
void check(NVSDK_NGX_Result r, const char* stage) {
    if (NVSDK_NGX_FAILED(r)) {
        std::fprintf(stderr, "DLSS %s failed (0x%08x)\n", stage, unsigned(r));
        throw std::runtime_error(stage);
    }
}

struct Runtime {
    VkDevice vk{};
    ID3D12Device* dx{};
    NVSDK_NGX_Parameter* caps{};
    bool initialized = false;
    uint32_t features = 0;

    bool init(const Device& d) {
        wchar_t path[32768];
        auto count = GetModuleFileNameW(reinterpret_cast<HMODULE>(&__ImageBase), path, 32768);
        if (!count || count >= 32768) return false;
        auto dir = std::filesystem::path(path).parent_path();
        bool rr = std::filesystem::is_regular_file(dir / "nvngx_dlssd.dll");
        bool sr = std::filesystem::is_regular_file(dir / "nvngx_dlss.dll");
        if (!rr && !sr) return false;
        const wchar_t* search = dir.c_str();
        NVSDK_NGX_FeatureCommonInfo info{};
        info.PathListInfo = {&search, 1};
        auto logs = std::filesystem::temp_directory_path() / "Tileink-NGX";
        std::filesystem::create_directories(logs);
        if (d.instance) {
            vk = reinterpret_cast<VkDevice>(d.device);
            check(NVSDK_NGX_VULKAN_Init_with_ProjectID(project, NVSDK_NGX_ENGINE_TYPE_CUSTOM,
                "1", logs.c_str(), reinterpret_cast<VkInstance>(d.instance),
                reinterpret_cast<VkPhysicalDevice>(d.physical), vk, nullptr, nullptr, &info), "Vulkan init");
        } else {
            dx = reinterpret_cast<ID3D12Device*>(d.device);
            check(NVSDK_NGX_D3D12_Init_with_ProjectID(project, NVSDK_NGX_ENGINE_TYPE_CUSTOM,
                "1", logs.c_str(), dx, &info), "DX12 init");
        }
        initialized = true;
        check(vk ? NVSDK_NGX_VULKAN_GetCapabilityParameters(&caps)
                 : NVSDK_NGX_D3D12_GetCapabilityParameters(&caps), "capabilities");
        auto supports = [&](const char* key) {
            int value = 0;
            return NVSDK_NGX_SUCCEED(caps->Get(key, &value)) && value != 0;
        };
        if (rr && supports(NVSDK_NGX_Parameter_SuperSamplingDenoising_Available)) features |= 1;
        if (sr && supports(NVSDK_NGX_Parameter_SuperSampling_Available)) features |= 2 | 4; // SR and native-resolution DLAA
        return features != 0;
    }
    void release(NVSDK_NGX_Parameter* p) {
        if (vk) NVSDK_NGX_VULKAN_DestroyParameters(p);
        else NVSDK_NGX_D3D12_DestroyParameters(p);
    }
    ~Runtime() {
        if (caps) release(caps);
        if (initialized) {
            if (vk) NVSDK_NGX_VULKAN_Shutdown1(vk);
            else NVSDK_NGX_D3D12_Shutdown1(dx);
        }
    }
};

constexpr NVSDK_NGX_PerfQuality_Value modes[] = {
    NVSDK_NGX_PerfQuality_Value_DLAA, NVSDK_NGX_PerfQuality_Value_MaxQuality,
    NVSDK_NGX_PerfQuality_Value_Balanced, NVSDK_NGX_PerfQuality_Value_MaxPerf
};

// The runtime is held by the native adapter, and outlives all of its views.
struct Context {
    Runtime& device;
    NVSDK_NGX_Parameter* params{};
    NVSDK_NGX_Handle* feature{};
    uint32_t mask, width, height;
    NVSDK_NGX_PerfQuality_Value quality;
    Context(Runtime& d, uint32_t effects, uint32_t preset, uint32_t mode, uint32_t w, uint32_t h)
        : device(d), mask(effects), width(w), height(h), quality(modes[mode]) {
        check(device.vk ? NVSDK_NGX_VULKAN_AllocateParameters(&params)
                        : NVSDK_NGX_D3D12_AllocateParameters(&params), "parameters");
        if (mask) {
            const char* hints[] = {
                NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_DLAA,
                NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_Quality,
                NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_Balanced,
                NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_Performance
            };
            params->Set(hints[mode], preset);
        }
    }
    ~Context() {
        if (feature) {
            if (device.vk) NVSDK_NGX_VULKAN_ReleaseFeature(feature);
            else NVSDK_NGX_D3D12_ReleaseFeature(feature);
        }
        if (params) device.release(params);
    }
    template<class Eval, class Resource>
    void setup(Eval& p, Resource* const* img, const Frame& frame, uint32_t w, uint32_t h) {
        p.pInMotionVectors = img[0];
        p.pInDepth = img[2];
        if constexpr (requires { p.Feature.pInColor; }) {
            p.Feature.pInColor = img[6];
            p.Feature.pInOutput = img[8];
        } else {
            p.pInNormals = img[1];
            p.pInDiffuseAlbedo = img[3];
            p.pInSpecularAlbedo = img[4];
            if (mask & 2) p.pInSpecularHitDistance = img[5];
            p.pInColor = img[6];
            if (mask & 4) p.pInDiffuseHitDistance = img[7];
            p.pInMotionVectorsReflections = img[8];
            p.pInOutput = img[9];
            p.pInWorldToViewMatrix = const_cast<float*>(frame.current.view);
            p.pInViewToClipMatrix = const_cast<float*>(frame.current.projection);
        }
        p.InRenderSubrectDimensions = {w,h};
        p.InReset = frame.index == 0;
        p.InMVScaleX = float(w);
        p.InMVScaleY = float(h);
        // The shared camera stores the sample position relative to pixel center.
        // NGX needs the opposite displacement of the projected image, in pixels.
        // Applying the sample offset here doubles the jitter on stationary edges.
        p.InJitterOffsetX = -frame.current.jitter[0];
        p.InJitterOffsetY = -frame.current.jitter[1];
        p.InPreExposure = p.InExposureScale = 1.0f;
    }
    void record(const Frame& frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* images) {
        NVSDK_NGX_DLSSD_Create_Params c{};
        c.InWidth = w;
        c.InHeight = h;
        c.InTargetWidth = width;
        c.InTargetHeight = height;
        c.InPerfQualityValue = quality;
        c.InDenoiseMode = NVSDK_NGX_DLSS_Denoise_Mode_DLUnified;
        c.InUseHWDepth = NVSDK_NGX_DLSS_Depth_Type_Linear;
        c.InRoughnessMode = NVSDK_NGX_DLSS_Roughness_Mode_Packed;
        c.InFeatureCreateFlags = NVSDK_NGX_DLSS_Feature_Flags_IsHDR |
            NVSDK_NGX_DLSS_Feature_Flags_MVLowRes | NVSDK_NGX_DLSS_Feature_Flags_AutoExposure;
        NVSDK_NGX_DLSS_Create_Params sr{};
        sr.Feature.InWidth = w;
        sr.Feature.InHeight = h;
        sr.Feature.InTargetWidth = width;
        sr.Feature.InTargetHeight = height;
        sr.Feature.InPerfQualityValue = quality;
        // Store 1 - hardware depth to retain precision in the FP16 guide.
        sr.InFeatureCreateFlags = c.InFeatureCreateFlags | NVSDK_NGX_DLSS_Feature_Flags_DepthInverted;
        const unsigned count = mask ? 10 : 9;
        if (device.vk) {
            auto cmd = reinterpret_cast<VkCommandBuffer>(command);
            if (!feature) check(mask
                ? NGX_VULKAN_CREATE_DLSSD_EXT1(device.vk,cmd,1,1,&feature,params,&c)
                : NGX_VULKAN_CREATE_DLSS_EXT1(device.vk,cmd,1,1,&feature,params,&sr), "Vulkan create");
            NVSDK_NGX_Resource_VK refs[10], *textures[10];
            for (unsigned i=0;i<count;++i) {
                const bool output = i + 1 == count;
                const auto format = mask && (i == 0 || i == 8) ? VK_FORMAT_R16G16_SFLOAT :
                    mask && (i == 2 || i == 5 || i == 7) ? VK_FORMAT_R32_SFLOAT :
                    VK_FORMAT_R16G16B16A16_SFLOAT;
                refs[i] = NVSDK_NGX_Create_ImageView_Resource_VK(
                    reinterpret_cast<VkImageView>(images[i+count]),reinterpret_cast<VkImage>(images[i]),
                    {VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1},format,
                    output ? width : w, output ? height : h, output);
                textures[i] = &refs[i];
            }
            if (!mask) {
                NVSDK_NGX_VK_DLSS_Eval_Params p{};
                setup(p,textures,frame,w,h);
                check(NGX_VULKAN_EVALUATE_DLSS_EXT(cmd,feature,params,&p), "Vulkan SR evaluate");
                return;
            }
            NVSDK_NGX_VK_DLSSD_Eval_Params p{};
            setup(p,textures,frame,w,h);
            check(NGX_VULKAN_EVALUATE_DLSSD_EXT(cmd,feature,params,&p), "Vulkan evaluate");
        } else {
            auto cmd = reinterpret_cast<ID3D12GraphicsCommandList*>(command);
            if (!feature) check(mask
                ? NGX_D3D12_CREATE_DLSSD_EXT(cmd,1,1,&feature,params,&c)
                : NGX_D3D12_CREATE_DLSS_EXT(cmd,1,1,&feature,params,&sr), "DX12 create");
            ID3D12Resource* textures[10];
            for (unsigned i=0;i<count;++i) textures[i]=reinterpret_cast<ID3D12Resource*>(images[i]);
            if (!mask) {
                NVSDK_NGX_D3D12_DLSS_Eval_Params p{};
                setup(p,textures,frame,w,h);
                check(NGX_D3D12_EVALUATE_DLSS_EXT(cmd,feature,params,&p), "DX12 SR evaluate");
                return;
            }
            NVSDK_NGX_D3D12_DLSSD_Eval_Params p{};
            setup(p,textures,frame,w,h);
            check(NGX_D3D12_EVALUATE_DLSSD_EXT(cmd,feature,params,&p), "DX12 evaluate");
        }
    }
};
}

TK_API uint32_t tileink_rr_version() {return 4;}
TK_API uint32_t tileink_dlss_features(Runtime* runtime) {return runtime->features;}
TK_API bool tileink_dlss_size(Runtime* runtime, uint32_t w, uint32_t h, uint32_t mode, uint32_t* size) noexcept {
    try {
        if (!mode || mode > 3 || !(runtime->features & 2)) return false;
        std::lock_guard guard(lock);
        unsigned maxW, maxH, minW, minH;
        float sharpness;
        return NVSDK_NGX_SUCCEED(NGX_DLSS_GET_OPTIMAL_SETTINGS(runtime->caps, w, h,
            modes[mode], size, size+1, &maxW, &maxH, &minW, &minH, &sharpness));
    } catch (...) {return false;}
}
TK_API void* tileink_rr_probe(const Device* dev) noexcept {
    try {
        std::lock_guard guard(lock);
        auto runtime = std::make_unique<Runtime>();
        if (runtime->init(*dev)) return runtime.release();
    } catch (...) {}
    return nullptr;
}
TK_API void tileink_rr_shutdown(Runtime* runtime) {
    std::lock_guard guard(lock);
    delete runtime;
}
TK_API void* tileink_rr_create(Runtime* device, uint32_t mask, uint32_t preset,
    uint32_t mode, uint32_t w, uint32_t h) noexcept {
    try {
        std::lock_guard guard(lock);
        if ((mask && mask != 14) || mode > 3 || !(device->features & (mask ? 1 : 2))) return nullptr;
        return new Context(*device, mask, preset, mode, w, h);
    } catch (...) {return nullptr;}
}
TK_API bool tileink_rr_record(Context* ctx, const Frame* frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* images) noexcept {
    try {
        std::lock_guard guard(lock);
        ctx->record(*frame,w,h,command,images);
        return true;
    } catch (...) {return false;}
}
TK_API void tileink_rr_destroy(Context* ctx) {
    std::lock_guard guard(lock);
    delete ctx;
}
