// Compare Eto et al. and the AMD GI-1.0 team (G1, G2 in the research credits).
// This table holds only current-frame irradiance. The work buffer
// tail is cleared with the ambient dispatch. Probes seed it before optics,
// and only resolve reads the sums. No sampling of partially filled entries.
#define HY_IR_BASE (16u+8u*HY_SIZE.x*HY_SIZE.y)
#define HY_IR_STRIDE 80u

#if HY_AMBIENT
void hy_clear_irradiance(uint2 p) {
    uint i=p.x+p.y*HY_SIZE.x;
    if(i<5u*HY_REUSE_SLOTS)next_queue.Store4(HY_IR_BASE+i*16u,0u.xxxx);
}
#endif

#if HY_PROBE || HY_OPTICS
// Every key word is nonzero. Claim each in order, keeping the actual cell,
// orientation, local plane, instance and material. A hash collision takes
// the unshared path. No spinlock or inter-wave wait is needed.
bool hy_claim_word(uint addr,uint key) {
    uint seen;
    next_queue.InterlockedCompareExchange(addr,0u,key,seen);
    return seen==0u || seen==key;
}
uint hy_claim_irradiance(HySurface m,float3 pos) {
    float3 x=pos/(4*asfloat(TI_RAW(21u).x));
    if(!all(abs(x)<8388607))return 0u;
    int3 cell=int3(floor(x+0.5f));
    int3 q=int3(round(m.g*4));
    int plane=int(round(2*dot(float3(q),x-float3(cell))));
    uint face=uint(q.x+4+(q.y+4)*16+(q.z+4)*256+((plane+16)<<12));
    uint obj=uint(m.slot),row=uint(m.row);
    uint key=asuint(cell.x)*73856093u+asuint(cell.y)*19349663u+asuint(cell.z)*83492791u+
        face*148193231u+obj*123927221u+row*718912319u;
    // Give a collision a second chance. The odd stride cannot alias
    // the first slot in a power-of-two table with at least two slots.
    uint hash=hy_hash(key);
    [loop]for(uint i=0u;i<2u;++i) {
        uint index=(hash+i*((hash>>16u)|1u))&(HY_REUSE_SLOTS-1u);
        uint a=HY_IR_BASE+index*HY_IR_STRIDE;
        if(all(abs(cell)<512) && obj<32768u) {
            // Three exact nonzero words. The high bit marks compact keys
            // so a wide key can never claim the same cell. The unit normal
            // and bounded local offset give face at most 17 bits.
            uint3 id=uint3(cell+512);
            if(!hy_claim_word(a,0x80000000u|id.x|(id.y<<10u)|(id.z<<20u)))continue;
            if(!hy_claim_word(a+4u,(obj<<17u)|face))continue;
            if(!hy_claim_word(a+8u,row+1u))continue;
        }else{
            if(!hy_claim_word(a,asuint(cell.x+8388608)))continue;
            if(!hy_claim_word(a+4u,asuint(cell.y+8388608)))continue;
            if(!hy_claim_word(a+8u,asuint(cell.z+8388608)))continue;
            if(!hy_claim_word(a+12u,face))continue;
            if(!hy_claim_word(a+16u,obj+1u))continue;
            if(!hy_claim_word(a+20u,row+1u))continue;
        }
        return a;
    }
    return 0u;
}
// Count zero-radiance samples too. At most one probe and two optical
// paths per pixel can contribute. Use 20 fractional bits and carry to
// preserve both dark interiors and isolated HDR lights with uint atomics.
void hy_add_irradiance(uint addr,float3 rgb) {
    float bound=4294967040.f/(3.f*float(HY_SIZE.x*HY_SIZE.y));
    [unroll]for(uint i=0u;i<3u;i++) {
        if(rgb[i]>0) {
            float hi=min(rgb[i]/4096.f,bound);
            uint lo=uint(frac(hi)*4294967296.f);
            uint old;
            next_queue.InterlockedAdd(addr+i*8u,lo,old);
            uint carry=uint(hi)+uint(old+lo<lo);
            if(carry!=0u)next_queue.InterlockedAdd(addr+i*8u+4u,carry);
        }
    }
}
void hy_deposit(uint a,float3 direct) {
    next_queue.InterlockedAdd(a+24u,1u);
    hy_add_irradiance(a+32u,direct);
}
// Indirect samples are conditional on extending a diffuse vertex. Their
// own count replaces both the outer and lobe selection probabilities.
void hy_deposit_indirect(uint a,float3 light) {
    next_queue.InterlockedAdd(a+28u,1u);
    hy_add_irradiance(a+56u,light);
}
#endif

#if HY_OPTICS
// Two exact 24-bit integers fit in two float channels. The first holds
// the 17-bit slot and a shared exponent. The second holds RGB mantissas.
// Zero is no record. Preserve the local estimator outside this range.
float2 hy_link(uint a,float3 weight) {
    float peak=max(weight.x,max(weight.y,weight.z));
    if(!(peak>0))return 0;
    int exponent=int(ceil(log2(peak)));
    if(exponent< -63 || exponent>63)return 0;
    uint3 q=uint3(saturate(weight*exp2(-float(exponent)))*255+0.5f);
    uint slot=(a-HY_IR_BASE)/HY_IR_STRIDE;
    return float2(slot|(uint(exponent+64)<<17u),q.x|(q.y<<8u)|(q.z<<16u));
}
#endif

#if HY_RESOLVE
float3 hy_irradiance_mean(uint addr,uint count) {
    if(count==0u)return 0;
    float3 rgb;
    [unroll]for(uint i=0u;i<3u;i++){
        uint2 sum=next_queue.Load2(addr+i*8u);
        rgb[i]=float(sum.y)*4096.f+float(sum.x)*(1.f/1048576.f);
    }
    return rgb/float(count);
}
float3 hy_read_irradiance(float2 link) {
    if(link.x<=0)return 0;
    uint index=uint(link.x)&0x1ffffu;
    uint a=HY_IR_BASE+index*HY_IR_STRIDE;
    float3 weight=hy_unpack_weight(link);
    uint2 count=next_queue.Load2(a+24u);
    return weight*(hy_irradiance_mean(a+32u,count.x)+hy_irradiance_mean(a+56u,count.y));
}
#endif
