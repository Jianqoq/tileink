#pragma once
#include "vk_train.h"
#include "vk_query.h"
#include "vk_clear.h"
#include "vk_update.h"
#include "vk_resolve.h"
#include "vk_lookup.h"

struct VkCache {
    using List=VkCommandBuffer;
    using Nrc=nrc::vulkan::Context;
    VkDevice device{};
    VkQueue queue{};
    VkPhysicalDevice gpu{};
    VkInstance instance{};
    VkDescriptorPool pool{};
    VkDescriptorSetLayout schema{};
    VkPipelineLayout layout{};
    VkPipeline programs[6]{};
    VkDescriptorSet sets[Slots]{},set{};
    VkBuffer buffers[4]{};
    VkDeviceMemory backing[4]{};
    VkImageView output{};
    unsigned serial=0;
    static void check(VkResult status){if(status!=VK_SUCCESS)throw std::runtime_error("Vulkan cache initialization failed");}
    ~VkCache(){
        if(!device)return;
        for(auto p:programs)vkDestroyPipeline(device,p,nullptr);
        vkDestroyPipelineLayout(device,layout,nullptr);
        vkDestroyDescriptorPool(device,pool,nullptr);
        vkDestroyDescriptorSetLayout(device,schema,nullptr);
        for(unsigned i=0;i<4;i++){
            vkDestroyBuffer(device,buffers[i],nullptr);
            vkFreeMemory(device,backing[i],nullptr);
        }
    }
    static VkDescriptorType type(unsigned i){
        return i<2?VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE:i==2?VK_DESCRIPTOR_TYPE_STORAGE_IMAGE:VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
    }
    void create(const Device& d,bool neural){
        device=reinterpret_cast<VkDevice>(d.device);
        queue=reinterpret_cast<VkQueue>(d.queue);
        gpu=reinterpret_cast<VkPhysicalDevice>(d.physical);
        instance=reinterpret_cast<VkInstance>(d.instance);
        VkDescriptorPoolSize sizes[]={{type(0),Slots*2},{type(2),Slots},{type(3),Slots*5}};
        VkDescriptorPoolCreateInfo pp{VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,nullptr,0,Slots,3,sizes};
        check(vkCreateDescriptorPool(device,&pp,nullptr,&pool));
        VkDescriptorSetLayoutBinding defs[8]{};
        for(unsigned i=0;i<8;i++)defs[i]={i,type(i),1,VK_SHADER_STAGE_COMPUTE_BIT};
        VkDescriptorSetLayoutCreateInfo dl{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,nullptr,0,8,defs};
        check(vkCreateDescriptorSetLayout(device,&dl,nullptr,&schema));
        VkPushConstantRange range{VK_SHADER_STAGE_COMPUTE_BIT,0,96};
        VkPipelineLayoutCreateInfo pl{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,nullptr,0,1,&schema,1,&range};
        check(vkCreatePipelineLayout(device,&pl,nullptr,&layout));
        for(auto& slot:sets){
            VkDescriptorSetAllocateInfo ai{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,nullptr,pool,1,&schema};
            check(vkAllocateDescriptorSets(device,&ai,&slot));
        }
        struct Code{const void* data;size_t size;};
        Code kernels[]={CODE(vk_train),CODE(vk_query),CODE(vk_clear),CODE(vk_update),CODE(vk_resolve),CODE(vk_lookup)};
        for(unsigned i=neural?0:2;i<(neural?2:6);i++){
            auto k=kernels[i];
            VkShaderModuleCreateInfo info{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,nullptr,0,k.size,static_cast<const uint32_t*>(k.data)};
            VkShaderModule shader{};
            check(vkCreateShaderModule(device,&info,nullptr,&shader));
            VkComputePipelineCreateInfo ci{VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO};
            ci.stage={VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,nullptr,0,VK_SHADER_STAGE_COMPUTE_BIT,shader,"main"};
            ci.layout=layout;
            auto result=vkCreateComputePipelines(device,VK_NULL_HANDLE,1,&ci,nullptr,&programs[i]);
            vkDestroyShaderModule(device,shader,nullptr);
            check(result);
        }
        if(neural)return;
        VkPhysicalDeviceMemoryProperties memory;
        vkGetPhysicalDeviceMemoryProperties(gpu,&memory);
        for(unsigned i=0;i<4;i++){
            VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,nullptr,0,gridBytes[i],VK_BUFFER_USAGE_STORAGE_BUFFER_BIT};
            check(vkCreateBuffer(device,&bi,nullptr,&buffers[i]));
            VkMemoryRequirements req;
            vkGetBufferMemoryRequirements(device,buffers[i],&req);
            unsigned j=0;
            for(;j<memory.memoryTypeCount;j++)
                if((req.memoryTypeBits&(1u<<j))&&(memory.memoryTypes[j].propertyFlags&VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT))break;
            if(j==memory.memoryTypeCount)throw std::runtime_error("No device-local cache memory");
            VkMemoryAllocateInfo alloc{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,nullptr,req.size,j};
            check(vkAllocateMemory(device,&alloc,nullptr,&backing[i]));
            check(vkBindBufferMemory(device,buffers[i],backing[i],0));
        }
    }
    void start(Nrc*& ctx){
        initLibrary(nrc::vulkan::Initialize,nrc::vulkan::Shutdown);
        ensure(Nrc::Create(device,gpu,instance,ctx));
    }
    void bind(const uint64_t* images,Nrc* ctx){
        set=sets[serial++%Slots];
        VkDescriptorImageInfo textures[3]{};
        VkDescriptorBufferInfo storage[5]{};
        VkWriteDescriptorSet writes[8]{};
        for(unsigned i=0;i<8;i++){
            auto& w=writes[i];
            w={VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,nullptr,set,i,0,1,type(i)};
            if(i<3){
                textures[i]={VK_NULL_HANDLE,reinterpret_cast<VkImageView>(images[3+i]),VK_IMAGE_LAYOUT_GENERAL};
                w.pImageInfo=&textures[i];
            }else{
                unsigned j=i-3;
                auto& b=storage[j];
                if(ctx){
                    auto& data=ctx->GetBuffers()->buffers[ids[j]];
                    b={data.resource,data.allocatedOffset,data.allocatedSize};
                }else b={buffers[j%4],0,VK_WHOLE_SIZE};
                w.pBufferInfo=&b;
            }
        }
        output=textures[2].imageView;
        vkUpdateDescriptorSets(device,8,writes,0,nullptr);
    }
    static void barrier(List list){
        VkMemoryBarrier b{VK_STRUCTURE_TYPE_MEMORY_BARRIER,nullptr,VK_ACCESS_MEMORY_WRITE_BIT,VK_ACCESS_MEMORY_READ_BIT|VK_ACCESS_MEMORY_WRITE_BIT};
        vkCmdPipelineBarrier(list,VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,0,1,&b,0,nullptr,0,nullptr);
    }
    void dispatch(List list,unsigned pass,const void* data,unsigned bytes,unsigned w,unsigned h){
        vkCmdBindPipeline(list,VK_PIPELINE_BIND_POINT_COMPUTE,programs[pass]);
        vkCmdBindDescriptorSets(list,VK_PIPELINE_BIND_POINT_COMPUTE,layout,0,1,&set,0,nullptr);
        vkCmdPushConstants(list,layout,VK_SHADER_STAGE_COMPUTE_BIT,0,bytes,data);
        vkCmdDispatch(list,(w+7)/8,(h+7)/8,1);
        barrier(list);
    }
};
