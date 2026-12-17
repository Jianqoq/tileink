// Bridge for the separately installed NVIDIA Real-Time Denoisers SDK.
#include "abi.h"
#include <algorithm>
#include <memory>
#include <cstdio>
#include <cstring>
#include <stdexcept>
#include <cmath>
#define NRD_INTEGRATION_ASSERT(expr, msg) do { if (!(expr)) throw std::runtime_error(msg); } while (0)
#include <NRD.h>
#include <NRI.h>
#include <Extensions/NRIHelper.h>
#ifdef _WIN32
#include <Extensions/NRIWrapperD3D12.h>
#endif
#include <Extensions/NRIWrapperVK.h>
#include <NRDIntegration.hpp>

namespace {
// A missing optional SDK capability must never invoke NRI's default debug break.
void NRI_CALL report(nri::Message type, const char* file, uint32_t line, const char* message, void*) {
    if (type == nri::Message::ERROR) std::fprintf(stderr, "NRI %s:%u: %s\n",file,line,message);
}
void NRI_CALL noBreak(void*) {}
using Type = nrd::ResourceType;
constexpr Type resources[] = {
    Type::IN_MV, Type::IN_NORMAL_ROUGHNESS, Type::IN_VIEWZ,
    Type::IN_PENUMBRA, Type::IN_DIFF_RADIANCE_HITDIST, Type::IN_SPEC_RADIANCE_HITDIST,
    Type::OUT_SHADOW_TRANSLUCENCY, Type::OUT_DIFF_RADIANCE_HITDIST, Type::OUT_SPEC_RADIANCE_HITDIST,
};
static_assert(std::size(resources) == ImageCount);

struct Context {
    nrd::Integration integration;
    nrd::DenoiserDesc methods[2]{};
    nrd::Identifier ids[2]{};
    uint32_t count = 0;
    uint32_t mask;
    bool vulkan;

    void add(nrd::Denoiser method) {
        ids[count] = count + 1;
        methods[count] = {ids[count], method};
        ++count;
    }
    void init(const Device& dev, uint16_t width, uint16_t height, uint32_t effects) {
        mask = effects;
        vulkan = dev.instance != 0;
        using D = nrd::Denoiser;
        if (mask & 1) add(D::SIGMA_SHADOW);
        switch (mask & 6) {
            case 6: add(mask & 8 ? D::RELAX_DIFFUSE_SPECULAR : D::REBLUR_DIFFUSE_SPECULAR); break;
            case 4: add(D::REBLUR_DIFFUSE); break;
            case 2: add(D::REBLUR_SPECULAR); break;
        }
        nrd::InstanceCreationDesc instance{};
        instance.denoisers = methods;
        instance.denoisersNum = count;
        nrd::IntegrationCreationDesc config{};
        config.resourceWidth = width;
        config.resourceHeight = height;
        config.queuedFrameNum = 8;
        config.autoWaitForIdle = false;
        nrd::Result result = nrd::Result::FAILURE;
        if (vulkan) {
            nri::QueueFamilyVKDesc queue{1, nri::QueueType::GRAPHICS, dev.family};
            nri::DeviceCreationVKDesc desc{};
            desc.callbackInterface = {report,noBreak,nullptr};
            desc.vkDevice = reinterpret_cast<void*>(dev.device);
            desc.vkInstance = reinterpret_cast<void*>(dev.instance);
            desc.vkPhysicalDevice = reinterpret_cast<void*>(dev.physical);
            desc.queueFamilies = &queue;
            desc.queueFamilyNum = 1;
            desc.minorVersion = uint8_t(dev.minor);
            result = integration.RecreateVK(config, instance, desc);
        }
#ifdef _WIN32
        else {
            auto native = reinterpret_cast<ID3D12CommandQueue*>(dev.queue);
            nri::QueueFamilyD3D12Desc queue{&native, 1, nri::QueueType::GRAPHICS};
            nri::DeviceCreationD3D12Desc desc{};
            desc.callbackInterface = {report,noBreak,nullptr};
            desc.d3d12Device = reinterpret_cast<ID3D12Device*>(dev.device);
            desc.queueFamilies = &queue;
            desc.queueFamilyNum = 1;
            desc.disableD3D12EnhancedBarriers = true;
            desc.disableNVAPIInitialization = true;
            result = integration.RecreateD3D12(config, instance, desc);
        }
#endif
        if (result != nrd::Result::SUCCESS) throw std::runtime_error("NRD device or pipeline creation failed");
    }

    void record(const Frame& frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* images) {
        integration.NewFrame();
        nrd::CommonSettings config{};
        std::copy_n(frame.current.view,16,config.worldToViewMatrix);
        std::copy_n(frame.previous.view,16,config.worldToViewMatrixPrev);
        std::copy_n(frame.current.projection,16,config.viewToClipMatrix);
        std::copy_n(frame.previous.projection,16,config.viewToClipMatrixPrev);
        std::copy_n(frame.current.jitter,2,config.cameraJitter);
        std::copy_n(frame.previous.jitter,2,config.cameraJitterPrev);
        for (int i=0;i<2;i++) {
            config.resourceSize[i] = config.resourceSizePrev[i] =
                config.rectSize[i] = config.rectSizePrev[i] = uint16_t(i ? h : w);
        }
        config.denoisingRange = 65000.0f;
        config.frameIndex = frame.index;
        config.accumulationMode = frame.index ? nrd::AccumulationMode::CONTINUE : nrd::AccumulationMode::CLEAR_AND_RESTART;
        if (integration.SetCommonSettings(config) != nrd::Result::SUCCESS)
            throw std::runtime_error("NRD rejected the camera or frame settings");
        if (mask & 1) {
            nrd::SigmaSettings sigma{};
            std::copy_n(frame.sun,3,sigma.lightDirection);
            if (integration.SetDenoiserSettings(ids[0], &sigma) != nrd::Result::SUCCESS)
                throw std::runtime_error("SIGMA rejected the light settings");
        }
        nrd::ResourceSnapshot snap{};
        snap.restoreInitialState = true;
        for (size_t i=0; i<ImageCount; i++) {
            if (!images[i]) continue;
            nrd::Resource resource{};
            resource.state = {nri::AccessBits::SHADER_RESOURCE_STORAGE, nri::Layout::SHADER_RESOURCE_STORAGE, nri::StageBits::COMPUTE_SHADER};
            // VK_FORMAT_A2B10G10R10_UNORM_PACK32 and VK_FORMAT_R16G16B16A16_SFLOAT
            if (vulkan) resource.vk = {images[i], i == Normal ? 64u : 97u};
#ifdef _WIN32
            else resource.d3d12.resource = reinterpret_cast<ID3D12Resource*>(images[i]);
#endif
            snap.SetResource(resources[i], resource);
        }
        if (vulkan) {
            nri::CommandBufferVKDesc desc{reinterpret_cast<void*>(command),nri::QueueType::GRAPHICS};
            integration.DenoiseVK(ids,count,desc,snap);
        }
#ifdef _WIN32
        else {
            nri::CommandBufferD3D12Desc desc{reinterpret_cast<ID3D12CommandList*>(command), nullptr};
            integration.DenoiseD3D12(ids,count,desc,snap);
        }
#endif
    }
};
}

TK_API uint32_t tileink_nrd_version() { return 2; }
TK_API void* tileink_nrd_create(const Device* device, uint32_t w, uint32_t h, uint32_t mask) noexcept {
    try {
        auto context = std::make_unique<Context>();
        context->init(*device, uint16_t(w), uint16_t(h), mask);
        return context.release();
    } catch (const std::exception& e) { std::fprintf(stderr,"NRD: %s\n",e.what()); return nullptr; }
}
TK_API bool tileink_nrd_record(void* handle, const Frame* frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* textures) noexcept {
    try {
        static_cast<Context*>(handle)->record(*frame,w,h,command,textures);
        return true;
    } catch (const std::exception& e) { std::fprintf(stderr,"NRD: %s\n",e.what()); return false; }
}
TK_API void tileink_nrd_destroy(void* handle) { delete static_cast<Context*>(handle); }
