// A single 8x8 workgroup builds quadrature for one compact source.
// Pick triangles by area times estimated emission. The Hammersley pair
// samples the triangle CDF and its interior using the CDF residual. Keep
// actual alpha and textured emission in the numerator (credits D36/D39).
groupshared float hy_area[1024];
groupshared float hy_block[128];
void hy_local_samples(uint2 p) {
    uint lane=(p.y&7u)*8u+p.x;
    uint4 group=hy_local_key(p.y>>3u);
    uint width=(group.z+63u)/64u;
    uint begin=lane*width;
    uint last=min(begin+width,group.z);
    float subtotal=0;
    [loop]for(uint i=begin;i<last;++i){
        float3 a=TI_LOAD(emitters,ti_emitter_at(group.y+i,2)).xyz;
        float4 b=TI_LOAD(emitters,ti_emitter_at(group.y+i,3));
        float area=length(cross(a,b.xyz))*max(b.w,1.0f/64.0f);
        hy_area[i]=area;
        subtotal+=area;
    }
    hy_block[64u+lane]=subtotal;
    [unroll]for(uint n=32u;n>0;n>>=1u) {
        GroupMemoryBarrierWithGroupSync();
        if(lane<n) {
            uint child=2u*(n+lane);
            hy_block[n+lane]=hy_block[child]+hy_block[child+1u];
        }
    }
    GroupMemoryBarrierWithGroupSync();
    float total=hy_block[1];
    if(!(total>0) || !isfinite(total)){
        TI_STORE(p+uint2(16,0),float4(0,0,0,0));
        return;
    }
    float u=(float(lane)+0.5f)*(1.0f/64.0f);
    float v=(float(reversebits(lane)>>26)+0.5f)*(1.0f/64.0f);
    float mass=u*total;
    uint node=1u;
    [unroll]for(uint level=0;level<6u;++level) {
        node*=2u;
        float left=hy_block[node];
        if(mass>=left && hy_block[node+1u]>0) {
            mass-=left;
            node++;
        }
    }
    uint first=(node-64u)*width;
    uint end=min(first+width,group.z);
    uint tri=first;
    float area=0;
    [loop]for(uint k=first;k<end;++k) {
        float weight=hy_area[k];
        if(weight>0) {area=weight;tri=k;}
        if(mass<weight)break;
        mass-=weight;
    }
    float2 bary=sqrt(saturate(mass/area))*float2(1-v,v);
    uint key=group.y+tri;
    float3 center=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz;
    float3 a=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
    float3 b=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
    TiEmitterRay r=(TiEmitterRay)0;
    r.emission=TI_LOAD(emitters,ti_emitter_at(key,0)).xyz;
    ti_mesh_endpoint(key,bary,r);
    float3 pos=center+a*(bary.x-1.0f/3.0f)+b*(bary.y-1.0f/3.0f);
    TI_STORE(p,float4(pos,float(tri)));
    TI_STORE(p+uint2(8,0),float4(cross(a,b)*0.5f,0));
    TI_STORE(p+uint2(16,0),float4(r.emission,total/area));
}
