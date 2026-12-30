// Bridge for the separately installed NVIDIA Real-Time Denoisers SDK.
#include "abi.h"
#include <algorithm>
#include <memory>
#include <cstdio>
#include <stdexcept>
#define NRD_INTEGRATION_ASSERT(expr, msg) do { if (!(expr)) throw std::runtime_error(msg); } while (0)
#include <NRD.h>
#include <NRI.h>
#include <Extensions/NRIHelper.h>
#ifdef _WIN32
#include <Extensions/NRIWrapperD3D12.h>
#endif
#include <Extensions/NRIWrapperVK.h>
#include <NRDIntegration.hpp>

static_assert(NRD_VERSION_MAJOR == 4 && NRD_VERSION_MINOR == 18 && NRD_VERSION_BUILD == 0);

namespace {
// A missing optional SDK capability must never invoke NRI's default debug break.
void NRI_CALL report(nri::Message type, const char* file, uint32_t line, const char* message, void*) {
    if (type == nri::Message::ERROR) std::fprintf(stderr, "NRI %s:%u: %s\n",file,line,message);
}
void NRI_CALL noBreak(void*) {}
using Type = nrd::ResourceType;
struct Context {
    nrd::Integration integration;
    // NRD counts submitted frames per integration. A camera cut, a new
    // light set or a visibility change restarts accumulation, not this clock.
    uint32_t sequence = 0;
    bool vulkan;
    SignalType signal;
    static constexpr nrd::Identifier id = 1;
    void init(const Device& dev, uint16_t width, uint16_t height, SignalType type) {
        signal = type;
        vulkan = dev.instance != 0;
        nrd::Denoiser method;
        switch (signal) {
        case SignalType::Penumbra: method = nrd::Denoiser::SIGMA_SHADOW; break;
        case SignalType::Specular: method = nrd::Denoiser::REBLUR_SPECULAR; break;
        case SignalType::DiffuseRelax: method = nrd::Denoiser::RELAX_DIFFUSE; break;
        case SignalType::DiffuseReblur: method = nrd::Denoiser::REBLUR_DIFFUSE; break;
        default: throw std::runtime_error("Unsupported NRD signal");
        }
        nrd::DenoiserDesc denoiser{id, method};
        nrd::InstanceCreationDesc instance{};
        instance.denoisers = &denoiser;
        instance.denoisersNum = 1;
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

    void record(const Frame& frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* images, bool confidence = false) {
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
        const auto material = [](uint32_t id) { return id < 4 ? static_cast<float>(id) : 999.0f; };
        config.isHistoryConfidenceAvailable = confidence;
        config.denoisingRange = frame.filters.common.range;
        config.disocclusionThreshold = frame.filters.common.disocclusion;
        config.disocclusionThresholdAlternate = frame.filters.common.alternate_disocclusion;
        config.strandThickness = frame.filters.common.strand_thickness;
        config.timeDeltaBetweenFrames = frame.filters.common.frame_time_ms;
        config.splitScreen = frame.filters.common.split_screen;
        config.strandMaterialID = material(frame.filters.common.strand_class);
        config.cameraAttachedReflectionMaterialID = material(frame.filters.common.attached_class);
        config.historyFixAlternatePixelStrideMaterialID = material(frame.filters.common.alternate_class);
        config.frameIndex = sequence++;
        config.accumulationMode = frame.index ? nrd::AccumulationMode::CONTINUE : nrd::AccumulationMode::CLEAR_AND_RESTART;
        if (integration.SetCommonSettings(config) != nrd::Result::SUCCESS)
            throw std::runtime_error("NRD rejected the camera or frame settings");
        if (signal == SignalType::Penumbra) {
            nrd::SigmaSettings sigma{};
            sigma.planeDistanceSensitivity = frame.filters.sigma.plane_sensitivity;
            sigma.maxStabilizedFrameNum = frame.filters.sigma.stabilization_frames;
            std::copy_n(frame.sun,3,sigma.lightDirection);
            if (integration.SetDenoiserSettings(id, &sigma) != nrd::Result::SUCCESS)
                throw std::runtime_error("SIGMA rejected the light settings");
        } else if (signal == SignalType::DiffuseRelax) {
            nrd::RelaxSettings settings{};
            settings.diffuseMaxAccumulatedFrameNum = frame.filters.relax.history_frames;
            settings.diffuseMaxFastAccumulatedFrameNum = frame.filters.relax.fast_frames;
            settings.historyFixFrameNum = frame.filters.relax.repair_frames;
            settings.historyFixBasePixelStride = frame.filters.relax.repair_stride;
            settings.historyFixAlternatePixelStride = frame.filters.relax.alternate_stride;
            settings.historyFixEdgeStoppingNormalPower = frame.filters.relax.normal_power;
            settings.fastHistoryClampingSigmaScale = frame.filters.relax.clamp_sigma;
            settings.diffusePrepassBlurRadius = frame.filters.relax.prepass_radius;
            settings.minHitDistanceWeight = frame.filters.relax.min_hit_weight;
            settings.spatialVarianceEstimationHistoryThreshold = frame.filters.relax.variance_frames;
            settings.diffusePhiLuminance = frame.filters.relax.luminance_scale;
            settings.lobeAngleFraction = frame.filters.relax.lobe_fraction;
            settings.atrousIterationNum = frame.filters.relax.iterations;
            settings.diffuseMinLuminanceWeight = frame.filters.relax.min_luminance_weight;
            settings.depthThreshold = frame.filters.relax.depth_threshold;
            settings.antilagSettings.accelerationAmount = frame.filters.relax.acceleration;
            settings.antilagSettings.spatialSigmaScale = frame.filters.relax.spatial_sigma;
            settings.antilagSettings.temporalSigmaScale = frame.filters.relax.temporal_sigma;
            settings.antilagSettings.resetAmount = frame.filters.relax.reset_amount;
            settings.minMaterialForDiffuse = static_cast<float>(frame.filters.relax.material_floor);
            settings.enableAntiFirefly = frame.filters.relax.anti_firefly != 0;
            if (integration.SetDenoiserSettings(id, &settings) != nrd::Result::SUCCESS)
                throw std::runtime_error("RELAX rejected the diffuse settings");
        } else {
            nrd::ReblurSettings settings{};
            settings.hitDistanceParameters.A = frame.filters.reblur.distance_base;
            settings.hitDistanceParameters.B = frame.filters.reblur.distance_depth;
            settings.hitDistanceParameters.C = frame.filters.reblur.distance_gloss;
            settings.antilagSettings.luminanceSigmaScale = frame.filters.reblur.lag_sigma;
            settings.antilagSettings.luminanceSensitivity = frame.filters.reblur.lag_sensitivity;
            settings.responsiveAccumulationSettings.roughnessThreshold = frame.filters.reblur.responsive_roughness;
            settings.responsiveAccumulationSettings.minAccumulatedFrameNum = frame.filters.reblur.responsive_frames;
            settings.convergenceSettings.s = frame.filters.reblur.convergence_scale;
            settings.convergenceSettings.b = frame.filters.reblur.convergence_bias;
            settings.convergenceSettings.p = frame.filters.reblur.convergence_fraction;
            settings.maxAccumulatedFrameNum = frame.filters.reblur.history_frames;
            settings.maxFastAccumulatedFrameNum = frame.filters.reblur.fast_frames;
            settings.maxStabilizedFrameNum = frame.filters.reblur.stabilization_frames;
            settings.historyFixFrameNum = frame.filters.reblur.repair_frames;
            settings.historyFixBasePixelStride = frame.filters.reblur.repair_stride;
            settings.historyFixAlternatePixelStride = frame.filters.reblur.alternate_stride;
            settings.fastHistoryClampingSigmaScale = frame.filters.reblur.clamp_sigma;
            settings.specularPrepassBlurRadius = frame.filters.reblur.prepass_radius;
            settings.minHitDistanceWeight = frame.filters.reblur.min_hit_weight;
            settings.minBlurRadius = frame.filters.reblur.min_radius;
            settings.maxBlurRadius = frame.filters.reblur.max_radius;
            settings.lobeAngleFraction = frame.filters.reblur.lobe_fraction;
            settings.roughnessFraction = frame.filters.reblur.roughness_fraction;
            settings.planeDistanceSensitivity = frame.filters.reblur.plane_sensitivity;
            settings.fireflySuppressorMinRelativeScale = frame.filters.reblur.outlier_scale;
            if (signal == SignalType::DiffuseReblur)
                settings.minMaterialForDiffuse = static_cast<float>(frame.filters.reblur.material_floor);
            else
                settings.minMaterialForSpecular = static_cast<float>(frame.filters.reblur.material_floor);
            settings.hitDistanceReconstructionMode = static_cast<nrd::HitDistanceReconstructionMode>(frame.filters.reblur.reconstruction);
            settings.enableAntiFirefly = frame.filters.reblur.anti_firefly != 0;
            settings.usePrepassOnlyForSpecularMotionEstimation = frame.filters.reblur.motion_only != 0;
            if (integration.SetDenoiserSettings(id, &settings) != nrd::Result::SUCCESS)
                throw std::runtime_error("REBLUR rejected the radiance settings");
        }
        nrd::ResourceSnapshot snap{};
        snap.restoreInitialState = true;
        const bool diffuse = signal == SignalType::DiffuseRelax || signal == SignalType::DiffuseReblur;
        const Type resources[ImageCount] = {
            Type::IN_MV, Type::IN_NORMAL_ROUGHNESS, Type::IN_VIEWZ,
            signal == SignalType::Penumbra ? Type::IN_PENUMBRA :
            diffuse ? Type::IN_DIFF_RADIANCE_HITDIST : Type::IN_SPEC_RADIANCE_HITDIST,
            signal == SignalType::Penumbra ? Type::OUT_SHADOW_TRANSLUCENCY :
            diffuse ? Type::OUT_DIFF_RADIANCE_HITDIST : Type::OUT_SPEC_RADIANCE_HITDIST,
        };
        const size_t count = ImageCount + size_t(confidence);
        for (size_t i=0; i<count; i++) {
            const bool hint = confidence && i == Filtered;
            nrd::Resource resource{};
            resource.state = {nri::AccessBits::SHADER_RESOURCE_STORAGE, nri::Layout::SHADER_RESOURCE_STORAGE, nri::StageBits::COMPUTE_SHADER};
            // VK_FORMAT_A2B10G10R10_UNORM_PACK32 and VK_FORMAT_R16G16B16A16_SFLOAT
            if (vulkan) resource.vk = {images[i], hint ? 100u : i == Normal ? 64u : 97u};
#ifdef _WIN32
            else resource.d3d12.resource = reinterpret_cast<ID3D12Resource*>(images[i]);
#endif
            const Type type = hint ? Type::IN_SPEC_CONFIDENCE :
                resources[i - size_t(confidence && i > Filtered)];
            snap.SetResource(type, resource);
        }
        if (vulkan) {
            nri::CommandBufferVKDesc desc{reinterpret_cast<void*>(command),nri::QueueType::GRAPHICS};
            integration.DenoiseVK(&id,1,desc,snap);
        }
#ifdef _WIN32
        else {
            nri::CommandBufferD3D12Desc desc{reinterpret_cast<ID3D12CommandList*>(command), nullptr};
            integration.DenoiseD3D12(&id,1,desc,snap);
        }
#endif
    }
};
}

TK_API uint32_t tileink_nrd_version() { return 6; }
TK_API void* tileink_nrd_create(const Device* device, uint32_t w, uint32_t h, SignalType type) noexcept {
    try {
        if (!w || !h || w > UINT16_MAX || h > UINT16_MAX) return nullptr;
        auto context = std::make_unique<Context>();
        context->init(*device, uint16_t(w), uint16_t(h), type);
        return context.release();
    } catch (const std::exception& e) { std::fprintf(stderr,"NRD: %s\n",e.what()); return nullptr; }
    catch (...) { return nullptr; }
}
TK_API bool tileink_nrd_record(void* handle, const Frame* frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* textures) noexcept {
    try {
        static_cast<Context*>(handle)->record(*frame,w,h,command,textures);
        return true;
    } catch (const std::exception& e) { std::fprintf(stderr,"NRD: %s\n",e.what()); return false; }
    catch (...) { return false; }
}
#ifdef TILEINK_NRD_HISTORY_CONFIDENCE
// Optional ABI 6 entry for a specular REBLUR frame with six images.
TK_API bool tileink_nrd_record_confidence(void* handle, const Frame* frame, uint32_t w, uint32_t h, uintptr_t command, const uint64_t* textures) noexcept {
    try {
        static_cast<Context*>(handle)->record(*frame,w,h,command,textures,true);
        return true;
    } catch (const std::exception& e) { std::fprintf(stderr,"NRD: %s\n",e.what()); return false; }
    catch (...) { return false; }
}
#endif
TK_API void tileink_nrd_destroy(void* handle) { delete static_cast<Context*>(handle); }
