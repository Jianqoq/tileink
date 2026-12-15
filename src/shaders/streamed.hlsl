// A cut is evaluated once per DAG node. Children can replace pieces in
// multiple coarser pages only after every parent is active and resident.
ByteAddressBuffer config : register(t0);
ByteAddressBuffer graph : register(t1);
ByteAddressBuffer pages : register(t2);
RWByteAddressBuffer cuts : register(u3);
RWByteAddressBuffer requests : register(u4);
ByteAddressBuffer clusters : register(t5);
Texture2D<float4> geometry : register(t6);
RWByteAddressBuffer winners : register(u7);
ByteAddressBuffer phase : register(t8);
RWTexture2D<float4> visibility : register(u9);
[numthreads(8,8,1)]
void clear_pages(uint3 tid:SV_DispatchThreadID){
    uint w,h;
    visibility.GetDimensions(w,h);
    if(tid.y<h)visibility[tid.xy]=0;
}
// One 144-byte config and one disjoint DAG cut per z slice. Page
// requests deliberately share the same atomic bitset across all slices.
float4x4 camera(uint offset){
    return transpose(float4x4(asfloat(config.Load4(offset+0)),asfloat(config.Load4(offset+16)),
        asfloat(config.Load4(offset+32)),asfloat(config.Load4(offset+48))));
}
groupshared uint selected[256];
uint select_page(uint instance,uint cut_base,uint id,bool localCut){
    uint offset=id*48;
    // Descendants cannot refine an inactive parent. Avoid the matrix,
    // projection bounds and page-table reads for a rejected subtree.
    // The atlas is 1024 texels wide. Use the spare low address bits
    // for an inclusive refinement weight in [0,256].
    uint coverage=256u;
    uint count=graph.Load(offset+32);
    if(count!=0){
        uint first=graph.Load(offset+28);
        for(uint j=0;j<count;j++){
            uint parent=graph.Load((first+j)*4);
            coverage=min(coverage,(localCut?selected[parent]:cuts.Load((cut_base+parent)*4))&1023u);
            if(coverage==0u)return 0u;
        }
    }
    uint4 lo=graph.Load4(offset),hi=graph.Load4(offset+16);
    uint4 view=config.Load4(instance+64);
    float4x4 m=camera(instance);
    float2 extent=float2(view.xy);
    if(config.Load(instance+108)!=0u){
        m[0]=asfloat(config.Load4(instance+112));
        m[1]=asfloat(config.Load4(instance+128));
        extent+=2.0f;
    }
    float scale=projected_scale(m,asfloat(lo.xyz),asfloat(hi.xyz),extent);
    // Start the transition below the requested tolerance. All parents
    // must admit the same pixel before their shared child can replace it.
    if(count!=0){
        float tolerance=asfloat(view.z);
        float blend=smoothstep(0.82f*tolerance,tolerance,scale*asfloat(lo.w));
        coverage=min(coverage,uint(round(blend*256.0f)));
    }
    bool wanted=scale>0 && coverage!=0u;
    uint start=config.Load(instance+80);
    if(wanted && start!=0xffffffffu){
        uint bit=start+id;
        requests.InterlockedOr((bit>>5)*4,1u<<(bit&31));
    }
    // The cut doubles as the GPU raster command: zero skips the page,
    // nonzero encodes the physical page address and its coverage.
    uint address=pages.Load(id*4);
    return wanted && address!=0xffffffffu ? (address|coverage) : 0u;
}

// For a bounded graph the entire dependency frontier fits in group
// memory. All lanes join the barrier, even on a partial level.
[numthreads(64,1,1)]
void traverse_local(uint3 gid:SV_GroupID,uint lane:SV_GroupIndex){
    uint instance=144*gid.z;
    uint count=config.Load(instance+100);
    uint cut_base=gid.z*count;
    for(uint start=0,end=count;end!=0;start+=8){
        uint2 level=phase.Load2(start);
        for(uint j=lane;j<level.y;j+=64){
            uint id=level.x+j;
            selected[id]=select_page(instance,cut_base,id,true);
        }
        GroupMemoryBarrierWithGroupSync();
        end=level.x;
    }
    for(uint node=lane;node<count;node+=64)
        cuts.Store((cut_base+node)*4,selected[node]);
}
[numthreads(64,1,1)]
void traverse(uint3 gid:SV_GroupID,uint lane:SV_GroupIndex){
    uint instance=144*gid.z;
    uint cut_base=gid.z*config.Load(instance+100);
    uint tid=(gid.y*65535+gid.x)*64+lane;
    uint2 level=phase.Load2(0);
    if(tid>=level.y)return;
    uint id=tid+level.x;
    cuts.Store((cut_base+id)*4,select_page(instance,cut_base,id,false));
}

[numthreads(8,8,1)]
void reset_hits(uint3 tid:SV_DispatchThreadID){
    uint2 size=config.Load2(0);
    if(any(tid.xy>=size))return;
    uint pixel=tid.y*size.x+tid.x;
    winners.Store2(8*pixel,uint2(asuint(1.0f),0xffffffffu));
    if(config.Load(8)!=0u)winners.Store(8*size.x*size.y+4*pixel,0u);
}
[numthreads(8,8,1)]
void publish(uint3 tid:SV_DispatchThreadID){
    uint2 size=config.Load2(0);
    if(any(tid.xy>=size))return;
    uint2 hit=winners.Load2(8*(tid.y*size.x+tid.x));
    uint count=0;
    if(config.Load(8)!=0u)count=winners.Load(8*size.x*size.y+4*(tid.y*size.x+tid.x));
    visibility[tid.xy]=float4(hit.y&65535,hit.y>>16,asfloat(hit.x),float(count));
}
float4 vertex_at(uint addr,float4x4 m){
    return mul(m,float4(geometry.Load(int3(page_xy(addr),0)).xyz,1));
}
float2 screen(float4 p,float2 size){return (p.xy/p.w*float2(0.5f,-0.5f)+0.5f)*size;}

// Parallelize large boxes within the whole group. Tiny triangles use
// one lane each. Homogeneous coverage clips eye-plane crossings without
// generating new primitive IDs or a second vertex stream.
groupshared uint largeCount;
groupshared uint largeIds[128];
void triangle_at(uint addr,uint lane,bool wide,uint instance,uint2 interval){
    uint3 tri=addr+uint3(geometry.Load(int3(page_xy(addr),0)).xyz);
    float4x4 m=camera(instance);
    float4 a=vertex_at(tri.x,m),b=vertex_at(tri.y,m),c=vertex_at(tri.z,m);
    if(max(a.w,max(b.w,c.w))<=0 || max(a.z,max(b.z,c.z))<0 ||
       max(a.w-a.z,max(b.w-b.z,c.w-c.z))<0)return;
    uint4 cfg=config.Load4(instance+80);
    uint4 view=config.Load4(instance+64);
    uint2 size=view.xy;
    int2 lo=0,hi=int2(size)-1;
    bool projected=min(a.w,min(b.w,c.w))>0;
    float2 sa=0,sb=0,sc=0;
    if(projected){
        float2 A=screen(a,size),B=screen(b,size),C=screen(c,size);
        // Quantize each endpoint exactly once, independent of vertex order.
        // Shared edges must produce opposite signs even at pixel centers.
        sa=round(A*256);sb=round(B*256);sc=round(C*256);
        lo=int2(clamp(ceil(min(sa,min(sb,sc))/256-0.5f),0,float2(size)));
        hi=int2(clamp(floor(max(sa,max(sb,sc))/256-0.5f),-1,float2(size)-1));
        if(any(hi<lo))return;
        // One pixel in the bounding box is not necessarily inside. Reject
        // mixed signs before building homogeneous edges. Zero on an edge
        // still requires the oriented top-left rule in both reductions.
        if(all(hi==lo)){
            float2 center=float2(lo)*256+128;
            float2 u=sa-center,v=sb-center,w=sc-center;
            precise float3 side=cross(float3(u.y,v.y,w.y),float3(u.x,v.x,w.x));
            if(any(side<0)&&any(side>0))return;
        }
    }
    // Tiny projected triangles frequently contain no pixel centers. Only
    // form homogeneous edges after the quantized coverage test succeeds.
    Edges e=edges_for(a,b,c);
    if(e.det==0 || !isfinite(e.det) || (cfg.z==0 && (e.det>0)==(cfg.y!=0)))return;
    uint2 extent=uint2(hi-lo+1);
    uint area=extent.x*extent.y;
    if(!wide && area>128){
        uint j;InterlockedAdd(largeCount,1,j);largeIds[j]=addr;return;
    }
    float orientation=sign(e.det);
    bool3 includeEdge=(orientation*e.x>0) | ((e.x==0) & (orientation*e.y<0));
    if(projected){
        float3 dx=float3(sc.x-sb.x,sa.x-sc.x,sb.x-sa.x)*orientation;
        float3 dy=float3(sc.y-sb.y,sa.y-sc.y,sb.y-sa.y)*orientation;
        includeEdge=(dy>0)|((dy==0)&(dx<0));
    }
    bool ids=phase.Load(0)!=0;
    for(uint t=wide?lane:0;t<area;t+=wide?64:1){
        uint2 pixel=uint2(lo);
        if(t!=0)pixel+=uint2(t%extent.x,t/extent.x);
        if(interval.x!=0u || interval.y!=256u){
            // A shared screen-space threshold partitions coarse and fine
            // coverage identically for every span and both visibility passes.
            uint rank=((pixel.x*73u+pixel.y*151u)^(pixel.x*pixel.y*2u))&255u;
            if(rank<interval.x || rank>=interval.y)continue;
        }
        float3 q=edge_values(e,float2(pixel)+0.5f,size)*orientation;
        float3 test=q;
        if(projected){
            float2 center=float2(pixel)*256+128;
            float2 u=sa-center,v=sb-center,w=sc-center;
            precise float3 side=cross(float3(u.y,v.y,w.y),float3(u.x,v.x,w.x));
            test=side*orientation;
        }
        if(any(test<0)||any((test==0)&(!includeEdge)))continue;
        float z=dot(q,float3(a.z,b.z,c.z))/abs(e.det);
        if(!(z>=0 && z<=1))continue;
        uint at=8*(pixel.y*size.x+pixel.x);
        uint code=asuint(abs(z));
        if(!ids){
            // Count before depth rejection, never again during the ID pass.
            if(config.Load(instance+96)!=0u)winners.InterlockedAdd(8*size.x*size.y+(at>>1),1u);
            winners.InterlockedMin(at,code);
        }
        else if(winners.Load(at)==code)winners.InterlockedMin(at+4,view.w+addr);
    }
}
void raster_cluster(uint id,uint instance,uint lane){
    uint cut_base=(instance/144)*config.Load(instance+100);
    uint4 c=clusters.Load4(id*16);
    uint command=cuts.Load((cut_base+c.x)*4);
    if(command==0u)return;
    uint2 interval=uint2(0u,command&1023u);
    if(c.y!=0xffffffffu)interval.x=cuts.Load((cut_base+c.y)*4)&1023u;
    if(interval.x>=interval.y)return;
    uint first=(command&~1023u)+c.z;
    if(lane==0)largeCount=0;
    GroupMemoryBarrierWithGroupSync();
    for(uint j=lane;j<c.w;j+=64)triangle_at(first+j,lane,false,instance,interval);
    GroupMemoryBarrierWithGroupSync();
    for(uint k=0;k<largeCount;k++)triangle_at(largeIds[k],lane,true,instance,interval);
}

[numthreads(64,1,1)]
void raster(uint3 gid:SV_GroupID,uint lane:SV_GroupIndex){
    uint id=gid.y*65535+gid.x;
    uint instance=144*gid.z;
    if(id<config.Load(instance+92))raster_cluster(id,instance,lane);
}
// Each physical slot describes a contiguous run of clusters. The DAG cut
// still uses stable virtual IDs. Synchronize before reusing wide-triangle IDs.
[numthreads(64,1,1)]
void raster_pages(uint3 gid:SV_GroupID,uint lane:SV_GroupIndex){
    uint instance=144*gid.z;
    uint id=gid.y*65535+gid.x;
    if(id>=config.Load(instance+104))return;
    uint slot=id/32;
    uint2 span=pages.Load2(4*(config.Load(instance+100)+2*slot));
    for(uint j=id%32;j<span.y;j+=32){
        raster_cluster(span.x+j,instance,lane);
        GroupMemoryBarrierWithGroupSync();
    }
}
