// The SDKs, generated shader arrays and their runtime libraries stay in the local build.
#include "../nrd/abi.h"
#include <NrcD3d12.h>
#include <NrcVk.h>
#include <cstdio>
#include <mutex>
#include <memory>
#include <stdexcept>
#include <array>
#include <type_traits>

namespace {
constexpr unsigned Slots=10, capacity=262144;
constexpr size_t gridBytes[]={8*capacity,4*capacity,16*capacity,16*capacity};
constexpr int ids[]={int(nrc::BufferIdx::QueryPathInfo),int(nrc::BufferIdx::TrainingPathInfo),
    int(nrc::BufferIdx::TrainingPathVertices),int(nrc::BufferIdx::QueryRadianceParams),int(nrc::BufferIdx::Counter)};
void ensure(nrc::Status status){
    if(status!=nrc::Status::OK){
        std::fprintf(stderr,"NRC status %d\n",int(status));
        throw std::runtime_error("NRC operation failed");
    }
}
struct Library {
    void (*stop)();
    Library(auto init,void (*shutdown)()):stop(shutdown){
        nrc::GlobalSettings options{};
        options.maxNumFramesInFlight=Slots;
        options.loggerFn=[](const char* msg,nrc::LogLevel level){
            if(level>=nrc::LogLevel::Warning)std::fprintf(stderr,"NRC: %s\n",msg);
        };
        ensure(init(options));
    }
    ~Library(){stop();}
};
void initLibrary(auto init,void (*stop)()){
    static std::mutex mutex;
    static std::array<std::unique_ptr<Library>,2> initialized;
    std::lock_guard guard(mutex);
    auto& entry=initialized[init==nrc::vulkan::Initialize];
    if(!entry)entry=std::make_unique<Library>(init,stop);
}
#define CODE(x) {x,sizeof(x)}
#include "dx.h"
#include "vk.h"
struct Cache{
    virtual ~Cache()=default;
    virtual void record(uintptr_t,const uint64_t*,uint32_t,const float*)=0;
    virtual void end()=0;
};
template<class Backend>
struct Session final:Cache{
    using Nrc=typename Backend::Nrc;
    Backend gpu;
    Nrc* ctx=nullptr;
    unsigned width=0,height=0,trainWidth=0,trainHeight=0;
    void init(const Device& device,uint32_t w,uint32_t h,bool neural,float extent,uint32_t tw,uint32_t th){
        width=w;height=h;
        if(neural){
            if(!tw||!th||tw>w||th>h)throw std::invalid_argument("invalid NRC training dimensions");
            trainWidth=tw;
            trainHeight=th;
        }else{
            // SHaRC has a separate, phase-rotated grid update policy.
            const unsigned stride=w*h>524288u?2u:1u;
            trainWidth=(w+stride-1)/stride;
            trainHeight=(h+stride-1)/stride;
        }
        gpu.create(device,neural);
        if(!neural)return;
        gpu.start(ctx);
        nrc::ContextSettings c{};
        c.sceneBoundsMin={-extent,-extent,-extent};
        c.sceneBoundsMax={extent,extent,extent};
        c.smallestResolvableFeatureSize=extent/1024.f;
        c.frameDimensions={w,h};
        c.trainingDimensions={trainWidth,trainHeight};
        c.includeDirectLighting=true;
        c.maxPathVertices=1;
        ensure(ctx->Configure(c));
    }
    ~Session(){if(ctx)Nrc::Destroy(*ctx);}
    void record(uintptr_t command,const uint64_t* images,uint32_t frame,const float* eye) override{
        auto list=reinterpret_cast<typename Backend::List>(command);
        gpu.bind(images,ctx);
        if(!ctx){
            struct Grid{uint32_t frame,capacity;float scale,pad,eye[4];};
            Grid grid{frame,capacity,100,0,{eye[0],eye[1],eye[2],0}};
            if(frame==0)gpu.dispatch(list,2,&grid,sizeof(grid),512,capacity/512);
            gpu.dispatch(list,3,&grid,sizeof(grid),trainWidth,trainHeight);
            gpu.dispatch(list,4,&grid,sizeof(grid),512,capacity/512);
            gpu.dispatch(list,5,&grid,sizeof(grid),width,height);
            return;
        }
        nrc::FrameSettings f{};
        f.proportionPrimarySegmentsToTrainOn=1.f;
        f.proportionUnbiased=1.f;
        f.numTrainingIterations=1;
        f.resolveMode=NrcResolveMode::ReplaceOutputWithQueryResult;
        f.usedTrainingDimensions={trainWidth,trainHeight};
        ensure(ctx->BeginFrame(list,f));
        NrcConstants constants{};
        static_assert(sizeof(constants)==96);
        ensure(ctx->PopulateShaderConstants(constants));
        if(constants.trainingDimensions.x!=trainWidth || constants.trainingDimensions.y!=trainHeight)
            throw std::runtime_error("NRC training dimensions changed");
        // Only the indirect diffuse field is supplied to the SDK. The
        // stream already contains complete paths, so query at vertex zero.
        constants.enableTerminationHeuristic=0;
        gpu.barrier(list);
        constants.pad0=frame;
        gpu.dispatch(list,0,&constants,sizeof(constants),trainWidth,trainHeight);
        gpu.dispatch(list,1,&constants,sizeof(constants),width,height);
        ensure(ctx->QueryAndTrain(list,nullptr));
        gpu.barrier(list);
        ensure(ctx->Resolve(list,gpu.output));
        gpu.barrier(list);
    }
    void end() override{if(ctx)ensure(ctx->EndFrame(gpu.queue));}
};
}
TK_API uint32_t tileink_cache_version(){return 2;}
TK_API void* tileink_cache_create(const Device* device,uint32_t w,uint32_t h,uint32_t neural,float extent,uint32_t tw,uint32_t th) noexcept{
    try{
        if(device->instance){
            auto ctx=std::make_unique<Session<VkCache>>();
            ctx->init(*device,w,h,neural!=0,extent,tw,th);
            return ctx.release();
        }
        auto ctx=std::make_unique<Session<DxCache>>();
        ctx->init(*device,w,h,neural!=0,extent,tw,th);
        return ctx.release();
    }catch(const std::exception& e){std::fprintf(stderr,"Cache: %s\n",e.what());return nullptr;}
}
TK_API void tileink_cache_destroy(Cache* cache){delete cache;}
TK_API bool tileink_cache_record(Cache* cache,uintptr_t command,const uint64_t* images,uint32_t frame,const float* eye) noexcept{
    try{cache->record(command,images,frame,eye);return true;}catch(...){return false;}
}
TK_API bool tileink_cache_end(Cache* cache) noexcept{
    try{cache->end();return true;}catch(...){return false;}
}
