// The SDKs, generated shader arrays and their runtime libraries stay in the local build.
#include "../rr/abi.h"
#include <NrcD3d12.h>
#include <NrcVk.h>
#include <dxgi1_4.h>
#include <cstdio>
#include <mutex>
#include <memory>
#include <stdexcept>
#include <array>
#include <type_traits>
#include <string>

namespace {
constexpr unsigned Slots = 10;
constexpr int ids[] = {int(nrc::BufferIdx::QueryPathInfo), int(nrc::BufferIdx::TrainingPathInfo),
                       int(nrc::BufferIdx::TrainingPathVertices), int(nrc::BufferIdx::QueryRadianceParams),
                       int(nrc::BufferIdx::Counter)};
void ensure(nrc::Status status) {
    if (status != nrc::Status::OK) {
        std::fprintf(stderr, "NRC status %d\n", int(status));
        throw std::runtime_error("NRC operation failed");
    }
}
struct Library {
    void (*stop)();
    std::wstring directory;
    Library(auto init, void (*shutdown)()) : stop(shutdown) {
        nrc::GlobalSettings options{};
        // Load CUDA runtime dependencies from the same directory as this
        // optional bridge, even when the application has a different cwd.
        HMODULE module{};
        if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                                    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                                reinterpret_cast<LPCWSTR>(&ensure), &module))
            throw std::runtime_error("NRC module unavailable");
        directory.resize(32768);
        auto len = GetModuleFileNameW(module, directory.data(), DWORD(directory.size()));
        if (len == 0 || len >= directory.size())
            throw std::runtime_error("NRC module path unavailable");
        directory.resize(len);
        directory.resize(directory.find_last_of(L"\\/") + 1);
        options.depsDirectoryPath = directory.c_str();
        options.maxNumFramesInFlight = Slots;
        options.loggerFn = [](const char *msg, nrc::LogLevel level) {
            if (level >= nrc::LogLevel::Warning)
                std::fprintf(stderr, "NRC: %s\n", msg);
        };
        ensure(init(options));
    }
    ~Library() { stop(); }
};
void initLibrary(auto init, void (*stop)()) {
    static std::mutex mutex;
    static std::array<std::unique_ptr<Library>, 2> initialized;
    std::lock_guard guard(mutex);
    auto &entry = initialized[init == nrc::vulkan::Initialize];
    if (!entry)
        entry = std::make_unique<Library>(init, stop);
}
#define CODE(x) {x, sizeof(x)}
#include "dx.h"
#include "vk.h"
struct Cache {
    virtual ~Cache() = default;
    virtual void record(uintptr_t, const uint64_t *, uint32_t) = 0;
    virtual void end() = 0;
};
template <class Backend> struct Session final : Cache {
    using Nrc = typename Backend::Nrc;
    Backend gpu;
    Nrc *ctx = nullptr;
    unsigned width = 0, height = 0, trainWidth = 0, trainHeight = 0;
    void init(const Device &device, uint32_t w, uint32_t h, const float *bounds) {
        width = w;
        height = h;
        trainWidth = (w + 7) / 8;
        trainHeight = (h + 7) / 8;
        gpu.create(device);
        gpu.start(ctx);
        nrc::ContextSettings c{};
        c.sceneBoundsMin = {bounds[0], bounds[1], bounds[2]};
        c.sceneBoundsMax = {bounds[3], bounds[4], bounds[5]};
        c.smallestResolvableFeatureSize = bounds[6];
        c.frameDimensions = {w, h};
        c.trainingDimensions = {trainWidth, trainHeight};
        c.includeDirectLighting = true;
        c.learnIrradiance = true;
        c.maxPathVertices = 1;
        ensure(ctx->Configure(c));
    }
    ~Session() {
        if (ctx)
            Nrc::Destroy(*ctx);
    }
    void record(uintptr_t command, const uint64_t *images, uint32_t frame) override {
        auto list = reinterpret_cast<typename Backend::List>(command);
        gpu.bind(images, ctx);
        nrc::FrameSettings f{};
        f.proportionPrimarySegmentsToTrainOn = 1.f;
        f.proportionUnbiased = 1.f;
        f.numTrainingIterations = 1;
        f.resolveMode = NrcResolveMode::AddQueryResultToOutput;
        f.usedTrainingDimensions = {trainWidth, trainHeight};
        ensure(ctx->BeginFrame(list, f));
        NrcConstants constants{};
        static_assert(sizeof(constants) == 96);
        ensure(ctx->PopulateShaderConstants(constants));
        if (constants.trainingDimensions.x != trainWidth || constants.trainingDimensions.y != trainHeight)
            throw std::runtime_error("NRC training dimensions changed");
        // The path shader has already selected a non-delta receiver. Each
        // SDK record describes the incoming light field at that vertex.
        constants.enableTerminationHeuristic = 0;
        gpu.barrier(list);
        constants.pad0 = frame;
        gpu.dispatch(list, 0, &constants, sizeof(constants), trainWidth, trainHeight);
        gpu.dispatch(list, 1, &constants, sizeof(constants), width, height);
        ensure(ctx->QueryAndTrain(list, nullptr));
        gpu.barrier(list);
        ensure(ctx->Resolve(list, gpu.output));
        gpu.barrier(list);
    }
    void end() override { ensure(ctx->EndFrame(gpu.queue)); }
};
} // namespace
TK_API uint32_t tileink_nrc_version() { return 1; }
TK_API void *tileink_nrc_create(const Device *device, uint32_t w, uint32_t h,
                                const float *bounds) noexcept {
    try {
        if (device->instance) {
            auto ctx = std::make_unique<Session<VkCache>>();
            ctx->init(*device, w, h, bounds);
            return ctx.release();
        }
        auto ctx = std::make_unique<Session<DxCache>>();
        ctx->init(*device, w, h, bounds);
        return ctx.release();
    } catch (const std::exception &e) {
        std::fprintf(stderr, "NRC: %s\n", e.what());
        return nullptr;
    }
}
TK_API void tileink_nrc_destroy(Cache *cache) { delete cache; }
TK_API bool tileink_nrc_record(Cache *cache, uintptr_t command, const uint64_t *images,
                               uint32_t frame) noexcept {
    try {
        cache->record(command, images, frame);
        return true;
    } catch (...) {
        return false;
    }
}
TK_API bool tileink_nrc_end(Cache *cache) noexcept {
    try {
        cache->end();
        return true;
    } catch (...) {
        return false;
    }
}
