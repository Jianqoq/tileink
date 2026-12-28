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
uint4 hy_cell(uint2 p,HyCascade c) {
    return hy_home(p,c.pitch);
}
uint hy_index_mask(){return (1u<<(firstbithigh(HY_SIZE.x*HY_SIZE.y)+1u))-1u;}
uint hy_owner(uint ticket){return (ticket&hy_index_mask())-1u;}
uint hy_cell_hash(uint4 key) {
    return hy_hash(hy_hash(key.x)^hy_hash(key.y+1u)^hy_hash(key.z+2u)^hy_hash(key.w+3u));
}
uint hy_slot(HyCascade c,uint4 key,uint2 p) {
    uint h=hy_cell_hash(key);
#if HY_GATHER
    // After the last merge, the directory holds contiguous signatures.
    // Fetch the whole probe sequence, then verify full keys on matches.
    // Hash collisions (including zero remapped to one) never alias cells.
    uint first=h&(c.slots-1u);
    uint tag=max(h,1u);
    // Only level zero is gathered. The minimum base capacity is 64.
    uint4 lo=frame_grid.Load4(4u*first);
    uint4 hi=frame_grid.Load4(4u*(first+4u));
    uint bits=dot(uint4(lo==tag),uint4(1,2,4,8))+dot(uint4(hi==tag),uint4(16,32,64,128));
    [loop]while(bits!=0u){
        uint slot=(first+firstbitlow(bits))&(c.slots-1u);
        if(all(frame_grid.Load4(hy_bin(c,slot,0u)+16u)==key))return slot;
        bits&=bits-1u;
    }
#else
    [loop]for(uint i=0;i<min(8u,c.slots);i++) {
        uint slot=(h+i)&(c.slots-1u);
        uint addr=c.base+slot*4u;
        uint owner;
#if HY_PROBE
        // An immutable pixel index is an atomic pointer to the entire key.
        frame_grid.InterlockedCompareExchange(addr,0u,(p.y*HY_SIZE.x+p.x+1u)|(h&~hy_index_mask()),owner);
        if(owner==0u)return slot;
#else
        owner=frame_grid.Load(addr);
        if(owner==0u)break;
#endif
        if(((h^owner)&~hy_index_mask())==0u && all(hy_cell(hy_coord(hy_owner(owner)),c)==key))return slot;
    }
#endif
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
    uint high=uint(hi)+uint(old>~low);
    if(high!=0u)frame_grid.InterlockedAdd(addr+4u,high);
}

void hy_probe(uint2 launch) {
    uint index=hy_task_index(launch);
    uint2 counts=next_queue.Load2(0u);
    if(index>=counts.x+counts.y)return;
    bool moreBounces=index<counts.x;
    if(!moreBounces)index=HY_SIZE.x*HY_SIZE.y-1u-(index-counts.x);
    uint item=next_queue.Load(16u+index*4u);
    uint2 p=hy_coord(item&HY_PIXEL_MASK);
    HySurface m=hy_load(gbuf,p);
    float3 value=0;
    float t=HY_INF;
    bool joint=(item&HY_JOINT)!=0;
    float3 emitted=0;
    bool resume=false;
    if(any(hy_diffuse(m)>0)){
        float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
        uint2 id=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
        uint seed=hy_seed(p,0x8ca02747u);
        float2 u=hy_draw(seed);
        float3 d=hy_cone(m.n,sqrt(1-u.y),u.x);
        TiHit hit;
        if(dot(d,m.g)<=0)t=0;
        else if(hy_closest(pos,d,id,m.g,hit)){
            t=hit.t;
            HySurface bounce=hy_decode(hit,-d,false,ti_camera_cone(pos).x);
            // The diffuse estimate gets direct emitters from NEE. Keep them
            // separate so only the reflection signal sees the ray's emission.
            if(joint)emitted=bounce.emission;
            resume=bounce.live>0 && bounce.transmit>0 && bounce.metal<1;
            if(bounce.live>0)value=hy_one_light(bounce,hit.position,-d,uint2(hit.obj,hit.prim),seed);
            if(moreBounces && any(hy_diffuse(bounce)>0) && bounce.back==0){
                float2 sample2=hy_draw(seed);
                float3 continuation=hy_cone(bounce.n,sqrt(1-sample2.y),sample2.x);
                TiHit second;
                if(dot(continuation,bounce.g)>0 && hy_closest(hit.position,continuation,uint2(hit.obj,hit.prim),bounce.g,second)){
                    HySurface other=hy_decode(second,-continuation,false,ti_camera_cone(hit.position).x);
                    if(other.live>0){
                        float3 more=hy_one_light(other,second.position,-continuation,uint2(second.obj,second.prim),seed);
                        float3 attenuation=hy_diffuse(bounce)*(1-hy_fresnel(bounce.f0,dot(bounce.n,-d)));
                        value+=attenuation*more*8;
                    }
                }
            }
        }else if(joint)emitted=hy_sky(d);
        if(joint) {
            if(resume)hy_enqueue_optics(p.x+p.y*HY_SIZE.x);
            float3 radiance=hy_cos_weight(m,normalize(HY_CAMERA-pos),d)*(emitted+value);
            if(!resume)feedback_out[p]=hy_reflected(hy_clean(radiance),t,t>=HY_INF?3:(t>0?2:0));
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
                    if(!any(value>0))break;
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
    uint2 owner=hy_coord(hy_owner(frame_grid.Load(c.base+slot*4u)));
    float3 x=hy_lattice(TI_LOAD(receivers,hy_plane(owner,3u)).xyz,c.pitch);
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
// Compute the parent stencil only once per active probe. The same angular
// interpolation weights apply to every non-empty cone in this cell.
float4 hy_integrate(HyCascade c,uint slot) {
    HyCascade farther=hy_cascade(1u);
    uint parents[8];float weights[8];
    bool prepared=false;
    float4 result=0;
    [loop]for(uint k=0;k<c.bins;k++) {
        uint addr=hy_bin(c,slot,k);
        uint2 count=frame_grid.Load2(addr);
        if(count.x==0u)continue;
        float4 v=float4(hy_sum(addr+8u),hy_sum(addr+16u),hy_sum(addr+24u),float(count.y));
        if(count.y<count.x && HY_LEVELS>1u){
            if(!prepared){
                HyStencil stencil=hy_parent_stencil(slot,c);
                [unroll]for(uint j=0;j<8u;j++)
                    parents[j]=hy_corner(farther,stencil,j,weights[j]);
                prepared=true;
            }
            float4 sum=0;
            [unroll]for(uint corner=0;corner<8u;corner++) {
                if(parents[corner]==~0u)continue;
                float4 cone=0;
                [unroll]for(uint child=0;child<4;child++)
                    cone+=asfloat(frame_grid.Load4(hy_bin(farther,parents[corner],k*4u+child)));
                sum+=cone*weights[corner];
            }
            if(sum.w>0)v+=float(count.x-count.y)*(sum/sum.w);
        }
        result+=v/float(count.x);
    }
    return result;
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
        } else if(frame_grid.Load(i*4u)!=0u) {
            uint4 key=hy_cell(hy_coord(hy_owner(frame_grid.Load(i*4u))),c);
            float4 v=hy_integrate(c,i);
            // At level zero each invocation owns this whole bin. Pack the
            // exact key beside the result, then replace its owner ticket.
            // The directory has four words per slot, so the seven wrap
            // entries fit without allocating another buffer.
            frame_grid.Store4(hy_bin(c,i,0u)+16u,key);
            uint tag=max(1u,hy_cell_hash(key));
            frame_grid.Store(4u*i,tag);
            if(i<7u)frame_grid.Store(4u*(c.slots+i),tag);
            frame_grid.Store4(hy_bin(c,i,0u),asuint(v));
        }
    }
}
#endif
#if HY_GATHER
float4 hy_gather(uint2 p, HySurface m) {
    float4 total=0;
    float support=0;
    float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    if(any(hy_diffuse(m)>0)){
        HyCascade c=hy_cascade(0);
        HyStencil stencil=hy_stencil(hy_lattice(pos,c.pitch),int3(round(m.n*8)));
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
    float confidence=saturate(total.w/max(support*float(HY_DIRS),1e-8f));
    float3 light=total.w>0?total.xyz/total.w:0;
    // With reconstruction, prefer the local ray over interpolation from
    // poorly observed angular bins. Leave unfiltered transport unchanged.
    bool filtered=TI_RAW(23u).w==2u && m.depth<HY_NRD_RANGE;
    if(any(hy_diffuse(m)>0) && (total.w<=0 || (filtered && confidence<1))){
        uint2 at=TI_LOAD(ambient,p).w>1.5f?hy_probe_anchor(p):p;
        float3 local=TI_LOAD(bounce_ray,at).rgb;
        light=lerp(local,light,confidence);
    }
    float3 v=hy_unit(HY_CAMERA-pos,m.n);
    float3 weight=(1-m.back)*(1-hy_fresnel(m.f0,dot(m.n,v)));
    return float4(hy_clean(light*weight),confidence);
}
#endif
