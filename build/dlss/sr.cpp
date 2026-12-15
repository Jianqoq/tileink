// DLSS Super Resolution. Each logical device owns
// one NGX initialization. Each viewport has private history and parameters.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d12.h>
#include <vulkan/vulkan.h>
#include <nvsdk_ngx_helpers.h>
#include <nvsdk_ngx_helpers_d3d.h>
#include <nvsdk_ngx_helpers_vk.h>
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
        bool sr = std::filesystem::is_regular_file(dir / "nvngx_dlss.dll");
        if (!sr) return false;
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
    uint32_t width,height;
    NVSDK_NGX_PerfQuality_Value quality;
    Context(Runtime& d, uint32_t mode, uint32_t w, uint32_t h)
        : device(d), width(w), height(h), quality(modes[mode]) {
        check(device.vk ? NVSDK_NGX_VULKAN_AllocateParameters(&params)
                        : NVSDK_NGX_D3D12_AllocateParameters(&params), "parameters");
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
        p.pInDepth = img[1];
        p.Feature.pInColor = img[2];
        p.Feature.pInOutput = img[3];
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
        NVSDK_NGX_DLSS_Create_Params sr{};
        sr.Feature.InWidth = w;
        sr.Feature.InHeight = h;
        sr.Feature.InTargetWidth = width;
        sr.Feature.InTargetHeight = height;
        sr.Feature.InPerfQualityValue = quality;
        // Store 1 - hardware depth to retain precision in the FP16 guide.
        sr.InFeatureCreateFlags = NVSDK_NGX_DLSS_Feature_Flags_IsHDR |
            NVSDK_NGX_DLSS_Feature_Flags_MVLowRes | NVSDK_NGX_DLSS_Feature_Flags_AutoExposure |
            NVSDK_NGX_DLSS_Feature_Flags_DepthInverted;
        if (device.vk) {
            auto cmd = reinterpret_cast<VkCommandBuffer>(command);
            if (!feature) check(NGX_VULKAN_CREATE_DLSS_EXT1(device.vk,cmd,1,1,&feature,params,&sr), "Vulkan create");
            NVSDK_NGX_Resource_VK refs[4], *textures[4];
            for (unsigned i=0;i<4;++i) {
                refs[i] = NVSDK_NGX_Create_ImageView_Resource_VK(
                    reinterpret_cast<VkImageView>(images[i+4]),reinterpret_cast<VkImage>(images[i]),
                    {VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1},VK_FORMAT_R16G16B16A16_SFLOAT,
                    i==3 ? width : w, i==3 ? height : h, i==3);
                textures[i] = &refs[i];
            }
            NVSDK_NGX_VK_DLSS_Eval_Params p{};
            setup(p,textures,frame,w,h);
            check(NGX_VULKAN_EVALUATE_DLSS_EXT(cmd,feature,params,&p), "Vulkan SR evaluate");
        } else {
            auto cmd = reinterpret_cast<ID3D12GraphicsCommandList*>(command);
            if (!feature) check(NGX_D3D12_CREATE_DLSS_EXT(cmd,1,1,&feature,params,&sr), "DX12 create");
            ID3D12Resource* textures[4];
            for (unsigned i=0;i<4;++i) textures[i]=reinterpret_cast<ID3D12Resource*>(images[i]);
            NVSDK_NGX_D3D12_DLSS_Eval_Params p{};
            setup(p,textures,frame,w,h);
            check(NGX_D3D12_EVALUATE_DLSS_EXT(cmd,feature,params,&p), "DX12 SR evaluate");
        }
    }
};
}

TK_API uint32_t tileink_sr_version() {return 3;}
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
TK_API void* tileink_sr_probe(const Device* dev) noexcept {
    try {
        std::lock_guard guard(lock);
        auto runtime = std::make_unique<Runtime>();
        if (runtime->init(*dev)) return runtime.release();
    } catch (...) {}
    return nullptr;
}
TK_API void tileink_sr_shutdown(Runtime* runtime) {
    std::lock_guard guard(lock);
    delete runtime;
}
TK_API void* tileink_sr_create(Runtime* device,
    uint32_t mode, uint32_t w, uint32_t h) noexcept {
    try {
        std::lock_guard guard(lock);
        if (mode > 3 || !(device->features & (2))) return nullptr;
        return new Context(*device, mode, w, h);
    } catch (...) {return nullptr;}
}
TK_API bool tileink_sr_record(Context* ctx, const Frame* frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* images) noexcept {
    try {
        std::lock_guard guard(lock);
        ctx->record(*frame,w,h,command,images);
        return true;
    } catch (...) {return false;}
}
TK_API void tileink_sr_destroy(Context* ctx) {
    std::lock_guard guard(lock);
    delete ctx;
}
