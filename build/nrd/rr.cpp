// Optional native-resolution DLSS Ray Reconstruction. Each logical device owns
// one NGX initialization. Each viewport has private history and parameters.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d12.h>
#include <vulkan/vulkan.h>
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
        std::fprintf(stderr, "DLSS RR %s failed (0x%08x)\n", stage, unsigned(r));
        throw std::runtime_error(stage);
    }
}

struct Runtime {
    VkDevice vk{};
    ID3D12Device* dx{};
    NVSDK_NGX_Parameter* caps{};
    bool initialized = false;

    bool init(const Device& d) {
        wchar_t path[32768];
        auto count = GetModuleFileNameW(reinterpret_cast<HMODULE>(&__ImageBase), path, 32768);
        if (!count || count >= 32768) return false;
        auto dir = std::filesystem::path(path).parent_path();
        if (!std::filesystem::is_regular_file(dir / "nvngx_dlssd.dll")) return false;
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
        int available = 0;
        return NVSDK_NGX_SUCCEED(caps->Get(NVSDK_NGX_Parameter_SuperSamplingDenoising_Available,&available))
            && available != 0;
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

// The runtime is held by the native adapter, and outlives all of its views.
struct Context {
    Runtime& device;
    NVSDK_NGX_Parameter* params{};
    NVSDK_NGX_Handle* feature{};
    uint32_t mask;
    Context(Runtime& d, uint32_t effects, uint32_t preset) : device(d), mask(effects) {
        check(device.vk ? NVSDK_NGX_VULKAN_AllocateParameters(&params)
                        : NVSDK_NGX_D3D12_AllocateParameters(&params), "parameters");
        params->Set(NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_DLAA,preset);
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
        p.pInNormals = img[1];
        p.pInDepth = img[2];
        p.pInDiffuseAlbedo = img[3];
        p.pInSpecularAlbedo = img[4];
        if (mask & 2) p.pInSpecularHitDistance = img[5];
        p.pInColor = img[6];
        if (mask & 4) p.pInDiffuseHitDistance = img[7];
        p.pInOutput = img[8];
        p.InRenderSubrectDimensions = {w,h};
        p.InReset = frame.index == 0;
        p.InMVScaleX = float(w);
        p.InMVScaleY = float(h);
        // The shared camera stores the sample position relative to pixel center.
        // NGX needs the opposite displacement of the projected image, in pixels.
        // Applying the sample offset here doubles the jitter on stationary edges.
        p.InJitterOffsetX = -frame.current.jitter[0];
        p.InJitterOffsetY = -frame.current.jitter[1];
        p.pInWorldToViewMatrix = const_cast<float*>(frame.current.view);
        p.pInViewToClipMatrix = const_cast<float*>(frame.current.projection);
        p.InPreExposure = p.InExposureScale = 1.0f;
    }
    void record(const Frame& frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* images) {
        NVSDK_NGX_DLSSD_Create_Params c{};
        c.InWidth = c.InTargetWidth = w;
        c.InHeight = c.InTargetHeight = h;
        c.InPerfQualityValue = NVSDK_NGX_PerfQuality_Value_DLAA;
        c.InDenoiseMode = NVSDK_NGX_DLSS_Denoise_Mode_DLUnified;
        c.InUseHWDepth = NVSDK_NGX_DLSS_Depth_Type_Linear;
        c.InRoughnessMode = NVSDK_NGX_DLSS_Roughness_Mode_Packed;
        c.InFeatureCreateFlags = NVSDK_NGX_DLSS_Feature_Flags_IsHDR |
            NVSDK_NGX_DLSS_Feature_Flags_MVLowRes | NVSDK_NGX_DLSS_Feature_Flags_AutoExposure;
        if (device.vk) {
            auto cmd = reinterpret_cast<VkCommandBuffer>(command);
            if (!feature) check(NGX_VULKAN_CREATE_DLSSD_EXT1(device.vk,cmd,1,1,&feature,params,&c), "Vulkan create");
            NVSDK_NGX_Resource_VK refs[9], *textures[9];
            for (unsigned i=0;i<9;++i) {
                refs[i] = NVSDK_NGX_Create_ImageView_Resource_VK(
                    reinterpret_cast<VkImageView>(images[i+9]),reinterpret_cast<VkImage>(images[i]),
                    {VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1},VK_FORMAT_R16G16B16A16_SFLOAT,w,h,i==8);
                textures[i] = &refs[i];
            }
            NVSDK_NGX_VK_DLSSD_Eval_Params p{};
            setup(p,textures,frame,w,h);
            check(NGX_VULKAN_EVALUATE_DLSSD_EXT(cmd,feature,params,&p), "Vulkan evaluate");
        } else {
            auto cmd = reinterpret_cast<ID3D12GraphicsCommandList*>(command);
            if (!feature) check(NGX_D3D12_CREATE_DLSSD_EXT(cmd,1,1,&feature,params,&c), "DX12 create");
            ID3D12Resource* textures[9];
            for (unsigned i=0;i<9;++i) textures[i]=reinterpret_cast<ID3D12Resource*>(images[i]);
            NVSDK_NGX_D3D12_DLSSD_Eval_Params p{};
            setup(p,textures,frame,w,h);
            check(NGX_D3D12_EVALUATE_DLSSD_EXT(cmd,feature,params,&p), "DX12 evaluate");
        }
    }
};
}

TK_API uint32_t tileink_rr_version() {return 2;}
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
TK_API void* tileink_rr_create(Runtime* device, uint32_t mask, uint32_t preset) noexcept {
    try {
        std::lock_guard guard(lock);
        return new Context(*device,mask,preset);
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
