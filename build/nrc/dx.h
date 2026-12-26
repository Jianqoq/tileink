#pragma once
#include <wrl/client.h>
#include "dx_train.h"
#include "dx_query.h"

struct DxCache {
    template <class T> using Ref = Microsoft::WRL::ComPtr<T>;
    using List = ID3D12GraphicsCommandList4 *;
    using Nrc = nrc::d3d12::Context;
    ID3D12Device *device;
    ID3D12CommandQueue *queue;
    Ref<ID3D12RootSignature> signature;
    Ref<ID3D12PipelineState> programs[2];
    Ref<ID3D12DescriptorHeap> heap;
    ID3D12Resource *buffers[5]{};
    unsigned stride = 0;
    unsigned serial = 0;
    ID3D12Resource *output = nullptr;
    D3D12_GPU_DESCRIPTOR_HANDLE gpu{};
    static void check(HRESULT status) {
        if (FAILED(status))
            throw std::runtime_error("DX12 cache initialization failed");
    }
    void create(const Device &d) {
        device = reinterpret_cast<ID3D12Device *>(d.device);
        Ref<IDXGIFactory4> factory;
        Ref<IDXGIAdapter1> adapter;
        check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
        check(factory->EnumAdapterByLuid(device->GetAdapterLuid(), IID_PPV_ARGS(&adapter)));
        DXGI_ADAPTER_DESC1 adapterInfo{};
        check(adapter->GetDesc1(&adapterInfo));
        if (adapterInfo.VendorId != 0x10de)
            throw std::runtime_error("NRC requires an NVIDIA adapter");
        queue = reinterpret_cast<ID3D12CommandQueue *>(d.queue);
        D3D12_DESCRIPTOR_RANGE ranges[] = {{D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 2, 0, 0, 0},
                                           {D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 2, 0, 2}};
        D3D12_ROOT_PARAMETER args[7]{};
        args[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
        args[0].DescriptorTable = {2, ranges};
        args[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        args[1].Constants = {8, 0, 24};
        for (unsigned i = 0; i < 5; i++) {
            args[2 + i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV;
            args[2 + i].Descriptor = {i + 3, 0};
        }
        D3D12_ROOT_SIGNATURE_DESC desc{7, args};
        Ref<ID3DBlob> blob;
        check(D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &blob, nullptr));
        check(device->CreateRootSignature(0, blob->GetBufferPointer(), blob->GetBufferSize(),
                                          IID_PPV_ARGS(&signature)));
        D3D12_DESCRIPTOR_HEAP_DESC hd{D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 3 * Slots,
                                      D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
        check(device->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&heap)));
        stride = device->GetDescriptorHandleIncrementSize(hd.Type);
        D3D12_SHADER_BYTECODE code[] = {CODE(dx_train), CODE(dx_query)};
        for (unsigned i = 0; i < 2; i++) {
            D3D12_COMPUTE_PIPELINE_STATE_DESC pipeline{};
            pipeline.pRootSignature = signature.Get();
            pipeline.CS = code[i];
            check(device->CreateComputePipelineState(&pipeline, IID_PPV_ARGS(&programs[i])));
        }
    }
    void start(Nrc *&ctx) {
        initLibrary(nrc::d3d12::Initialize, nrc::d3d12::Shutdown);
        Ref<ID3D12Device5> d;
        check(device->QueryInterface(IID_PPV_ARGS(&d)));
        ensure(Nrc::Create(d.Get(), ctx));
    }
    void bind(const uint64_t *images, Nrc *ctx) {
        for (unsigned i = 0; i < 5; i++) {
            const auto &desc = ctx->GetBuffers()->buffers[ids[i]];
            buffers[i] = desc.resource;
        }
        unsigned offset = 3 * (serial++ % Slots) * stride;
        auto cpu = heap->GetCPUDescriptorHandleForHeapStart();
        gpu = heap->GetGPUDescriptorHandleForHeapStart();
        gpu.ptr += offset;
        cpu.ptr += offset;
        for (unsigned i = 0; i < 2; i++) {
            device->CreateShaderResourceView(reinterpret_cast<ID3D12Resource *>(images[i]), nullptr, cpu);
            cpu.ptr += stride;
        }
        output = reinterpret_cast<ID3D12Resource *>(images[2]);
        device->CreateUnorderedAccessView(output, nullptr, nullptr, cpu);
    }
    static void barrier(List list) {
        D3D12_RESOURCE_BARRIER b{};
        b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
        list->ResourceBarrier(1, &b);
    }
    void dispatch(List list, unsigned pass, const void *data, unsigned bytes, unsigned w, unsigned h) {
        list->SetComputeRootSignature(signature.Get());
        auto *descriptors = heap.Get();
        list->SetDescriptorHeaps(1, &descriptors);
        list->SetComputeRootDescriptorTable(0, gpu);
        list->SetComputeRoot32BitConstants(1, bytes / 4, data, 0);
        for (unsigned i = 0; i < 5; i++)
            list->SetComputeRootUnorderedAccessView(i + 2, buffers[i]->GetGPUVirtualAddress());
        list->SetPipelineState(programs[pass].Get());
        list->Dispatch((w + 7) / 8, (h + 7) / 8, 1);
        barrier(list);
    }
};
