// Diffuse split radiance cascades. Construct only at visible receivers.
// A ray with its first hit in interval k deposits transmission in levels
// below k and radiance in k. It says nothing about any farther interval.
#define HY_LEVELS TI_RAW(0u).w
#define HY_PITCH asfloat(TI_RAW(21u).x)
#define HY_DIRS TI_RAW(21u).y
#define HY_CAPACITY TI_RAW(21u).z
struct HyCascade {
    uint level,base,slots,bins;
    float pitch;
};
HyCascade hy_cascade(uint level) {
    HyCascade c;
    c.level=level;
    c.base=0;
    [loop]for(uint i=0;i<level;i++) {
        uint scale=1u<<(2u*i);
        c.base+=max(1u,HY_CAPACITY/scale)*(16u+32u*HY_DIRS*scale);
    }
    c.slots=max(1u,HY_CAPACITY>>(2u*level));
    c.bins=HY_DIRS<<(2u*level);
    c.pitch=HY_PITCH*float(1u<<level);
    return c;
}
uint hy_bin(HyCascade c,uint slot,uint k) {
    return c.base+16u*c.slots+(slot*c.bins+k)*32u;
}
uint2 hy_coord(uint id) {
    return uint2(id%HY_SIZE.x,id/HY_SIZE.x);
}
// Compare actual cells, not just hashes. Quantized surface orientation
// and local plane offset keep opposing faces of thin walls apart.
uint4 hy_key(int3 cell, int3 q, int plane) {
    uint code=uint(q.x+8)|(uint(q.y+8)<<5)|(uint(q.z+8)<<10)|(uint(plane+64)<<15);
    return uint4(asuint(cell),code);
}
uint4 hy_cell(uint2 p,HyCascade c) {
    int3 q=int3(round(TI_LOAD(gbuf,p).xyz*8));
    float3 x=TI_LOAD(receivers,hy_plane(p,3u)).xyz/c.pitch;
    return hy_key(int3(floor(x)),q,int(round(dot(frac(x),float3(q))*2)));
}
uint hy_slot(HyCascade c,uint4 key,uint2 p) {
    uint h=hy_hash(hy_hash(key.x)^hy_hash(key.y+1u)^hy_hash(key.z+2u)^hy_hash(key.w+3u));
    [loop]for(uint i=0;i<min(8u,c.slots);i++) {
        uint slot=(h+i)&(c.slots-1u);
        uint addr=c.base+slot*16u;
        uint owner;
#if HY_PROBE
        // An immutable pixel index is an atomic pointer to the entire key.
        frame_grid.InterlockedCompareExchange(addr,0u,p.y*HY_SIZE.x+p.x+1u,owner);
        if(owner==0u)return slot;
#else
        owner=frame_grid.Load(addr);
        if(owner==0u)break;
#endif
        if(all(hy_cell(hy_coord(owner-1u),c)==key))return slot;
    }
    return ~0u;
}
#if HY_PROBE
// A pair of 32-bit adds with carry works without GPU int64/float atomics.
// A bucket accumulates each channel at 20 fractional bits. The HDR bound
// prevents overflow even for a single probe covering the entire image.
void hy_add(uint addr,float x) {
    float hi=min(x/4096.0f,4294967040.0f/float(HY_SIZE.x*HY_SIZE.y));
    uint low=uint(frac(hi)*4294967296.0f);
    uint old;
    frame_grid.InterlockedAdd(addr,low,old);
    frame_grid.InterlockedAdd(addr+4u,uint(hi)+uint(old>~low));
}
void hy_probe(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float3 value=0;
    float t=HY_INF;
    if(any(hy_diffuse(m)>0)){
        float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
        uint2 id=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
        uint seed=hy_seed(p,0x8ca02747u);
        float2 u=hy_draw(seed);
        float3 d=hy_cone(m.n,sqrt(1-u.y),u.x);
        TiHit hit;
        if(dot(d,m.g)<=0)t=0;
        else if(ti_closest_from(pos,d,0,HY_INF,8u,id,hit)){
            t=hit.t;
            HySurface bounce=hy_decode(hit,-d,false,ti_camera_cone(pos).x);
            // Direct emissive/sky hits are already sampled by NEE. A
            // reflector lit by another light is a true indirect path.
            if(bounce.live>0)value=hy_one_light(bounce,hit.position,-d,uint2(hit.obj,hit.prim),seed);
        }
        uint direction=min(uint(u.x*HY_DIRS),HY_DIRS-1u);
        u.x=frac(u.x*HY_DIRS);
        [loop]for(uint level=0;level<HY_LEVELS;level++) {
            HyCascade c=hy_cascade(level);
            uint slot=hy_slot(c,hy_cell(p,c),p);
            bool last=level+1u==HY_LEVELS || t<=HY_PITCH*4*float(1u<<(2u*level));
            if(slot!=~0u){
                uint addr=hy_bin(c,slot,direction);
                frame_grid.InterlockedAdd(addr,1u);
                if(last){
                    frame_grid.InterlockedAdd(addr+4u,1u);
                    hy_add(addr+8u,value.x);
                    hy_add(addr+16u,value.y);
                    hy_add(addr+24u,value.z);
                }
            }
            if(last)break;
            u*=2;
            direction=direction*4u+uint(u.x)+2u*uint(u.y);
            u=frac(u);
        }
    }
    // Preserve the exact path for table exhaustion and unfilled cones.
    TI_STORE(p,float4(value,t));
}
#endif
#if HY_MERGE || HY_GATHER
// Cell centers live at half-integers. The plane offset is local to the
// cell so that a large world coordinate never enters a normal dot product.
struct HyStencil {
    int3 cell, q;
    float3 f;
    int plane, lo, hi;
};
HyStencil hy_stencil(float3 x,int3 q) {
    HyStencil s;
    s.cell=int3(floor(x-0.5f));
    s.f=frac(x-0.5f);
    s.q=q;
    int3 a=min(q,int3(0,0,0)),b=max(q,int3(0,0,0));
    s.lo=2*(a.x+a.y+a.z);
    s.hi=2*(b.x+b.y+b.z);
    int3 home=int3(floor(x));
    int3 shift=(home-s.cell)*q;
    s.plane=int(round(2*dot(frac(x),float3(q))))+2*(shift.x+shift.y+shift.z);
    return s;
}
// Validate corners against the same oriented receiver plane. An empty
// corner contributes neither radiance nor weight, unlike a valid dark one.
uint hy_corner(HyCascade c,HyStencil s,uint i,out float w) {
    int3 a=int3(i&1u,(i>>1u)&1u,i>>2u);
    float3 t=lerp(1-s.f,s.f,float3(a));
    w=t.x*t.y*t.z;
    int3 j=s.q*a;
    int plane=s.plane-2*(j.x+j.y+j.z);
    if(w<=0 || plane<s.lo || plane>s.hi)return ~0u;
    return hy_slot(c,hy_key(s.cell+a,s.q,plane),0u);
}
#endif
#if HY_MERGE
float hy_sum(uint addr) {
    uint2 w=frame_grid.Load2(addr);
    return float(w.y)*4096.0f+float(w.x)*(1.0f/1048576.0f);
}
// Project the center onto the quantized plane, not onto the arbitrary
// first pixel that won insertion. That pixel can change between frames.
HyStencil hy_parent_stencil(uint slot,HyCascade c) {
    uint2 owner=hy_coord(frame_grid.Load(c.base+slot*16u)-1u);
    float3 x=TI_LOAD(receivers,hy_plane(owner,3u)).xyz/c.pitch;
    int3 q=int3(round(TI_LOAD(gbuf,owner).xyz*8));
    float3 axis=float3(q);
    float height=round(2*dot(frac(x),axis))*0.5f;
    float3 planeCenter=0.5f+axis*((height-dot(float3(0.5f,0.5f,0.5f),axis))/max(1,dot(axis,axis)));
    return hy_stencil((floor(x)+planeCenter)*0.5f,q);
}
float4 hy_interval(HyCascade c,uint slot,uint k) {
    uint addr=hy_bin(c,slot,k);
    uint2 count=frame_grid.Load2(addr);
    if(count.x==0u)return 0;
    float4 v=float4(hy_sum(addr+8u),hy_sum(addr+16u),hy_sum(addr+24u),float(count.y));
    if(count.y<count.x && c.level+1u<HY_LEVELS){
        HyCascade farther=hy_cascade(c.level+1u);
        HyStencil stencil=hy_parent_stencil(slot,c);
        float4 sum=0;
        [loop]for(uint corner=0;corner<8u;corner++) {
            float w;
            uint parent=hy_corner(farther,stencil,corner,w);
            if(parent==~0u)continue;
            float4 cone=0;
            [unroll]for(uint child=0;child<4;child++)
                cone+=asfloat(frame_grid.Load4(hy_bin(farther,parent,k*4u+child)));
            sum+=cone*w;
        }
        if(sum.w>0)v+=float(count.x-count.y)*(sum/sum.w);
    }
    return v/float(count.x);
}
// Dispatch back to front. A nonzero level needs its directional bins
// for the next interval. The finest level only feeds diffuse receivers,
// so integrate it once per probe and reuse the first bin for the result.
void hy_merge_intervals(uint2 p) {
    uint level=cache_read.Load(0);
    HyCascade c=hy_cascade(level);
    uint n=level==0u?c.slots:c.slots*c.bins;
    [loop]for(uint i=p.x+p.y*HY_SIZE.x;i<n;i+=HY_SIZE.x*HY_SIZE.y){
        if(level!=0u) {
            float4 v=hy_interval(c,i/c.bins,i%c.bins);
            frame_grid.Store4(hy_bin(c,i/c.bins,i%c.bins),asuint(v));
        } else if(frame_grid.Load(i*16u)!=0u) {
            float4 v=0;
            [loop]for(uint k=0;k<c.bins;k++)v+=hy_interval(c,i,k);
            frame_grid.Store4(hy_bin(c,i,0u),asuint(v));
        }
    }
}
#endif
#if HY_GATHER
void hy_gather(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float4 total=0;
    float support=0;
    float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    if(any(hy_diffuse(m)>0)){
        HyCascade c=hy_cascade(0);
        HyStencil stencil=hy_stencil(pos/c.pitch,int3(round(m.n*8)));
        [loop]for(uint i=0;i<8u;i++) {
            float w;
            uint slot=hy_corner(c,stencil,i,w);
            if(slot==~0u)continue;
            // Each occupied angular bin carries a confidence. Interpolate
            // numerator and confidence together to preserve constant light.
            total+=asfloat(frame_grid.Load4(hy_bin(c,slot,0u)))*w;
            support+=w;
        }
    }
    float3 light=total.w>0?total.xyz/total.w:TI_LOAD(bounce_ray,p).rgb;
    float confidence=saturate(total.w/max(support*float(HY_DIRS),1e-8f));
    float3 v=hy_unit(HY_CAMERA-pos,m.n);
    float3 weight=hy_diffuse(m)*(1-m.back)*(1-hy_fresnel(m.f0,dot(m.n,v)));
    TI_STORE(p,float4(hy_clean(light*weight),confidence));
}
#endif
