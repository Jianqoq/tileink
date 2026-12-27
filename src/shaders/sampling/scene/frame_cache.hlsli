// The ORCA-only path can reuse its full seed pixels. SHaRC updates
// are separate paths and query only previously resolved lighting.
#if TI_ORCA
struct TiFrameVertex {
    float3 position,normal,prefix,throughput;
    uint material;
};
#endif

bool ti_frame_diffuse(float4 m[16],float alpha2){
#if TI_TUNE_ORCA
    return m[8].z==0 && m[8].w<=0 && m[1].x<0.5f && alpha2>=asfloat(TI_RAW(22).w);
#else
    return m[8].z==0 && m[8].w<=0 && m[1].x<0.5f && alpha2>=0.01500625f;
#endif
}

bool ti_frame_pixel(inout uint2 p){
    uint2 size=settings.region.xy;
    if(any(p>=size))return false;
#if TI_ORCA_RECONSTRUCT && !TI_FRAME_SEED
    return nee_output.Load(ti_at_pixel(p)+20u)!=~0u;
#else
    const bool seed=TI_FRAME_SEED!=0;
#ifdef TI_FRAME_CELL
    const uint2 extent=TI_FRAME_CELL;
    if(seed && any(p>=size/extent))return false;
    uint2 cell=seed?p:p/extent;
    uint col=cell.x,row=cell.y;
    uint2 lo=cell*extent;
#else
    uint2 plan=TI_RAW(22).xy; // seed count, stratified rows
    // Divide the exact budget among rows, spreading the remainder evenly.
    // The inverse floor partition assigns a unique cell to every pixel.
    uint row=seed?p.y:((p.y+1u)*plan.y-1u)/size.y;
    if(row>=plan.y)return false;
    uint extra=plan.x%plan.y;
    uint columns=plan.x/plan.y+((row+1u)*extra)/plan.y-(row*extra)/plan.y;
    uint col=seed?p.x:((p.x+1u)*columns-1u)/size.x;
    if(col>=columns)return false;
    uint2 cell=uint2(col,row),grid=uint2(columns,plan.y);
    uint2 lo=cell*size/grid,extent=(cell+1u)*size/grid-lo;
#endif
    uint h=ti_pcg(ti_pcg(col+row*size.x)^9031765u);
    // Rotate each stratum without depending on visibility, previous
    // radiance, frame rate, or which lanes made it through the last bounce.
    uint time=settings.region.w;
    uint2 random=uint2(h,h>>16u)+time*uint2(49403u,37349u);
    uint2 selected=lo+(((random&65535u)*extent)>>16u);
#if TI_ORCA_RECONSTRUCT && TI_FRAME_SEED
    // Both candidates belong to this unique stratum, including the
    // ragged edge. Ties keep the rotating candidate. The marker outlives
    // the seed dispatch and is consumed before the Local queue reuses it.
    uint2 second=lo+extent-1u-(selected-lo);
    uint a=nee_output.Load(ti_at_pixel(selected)+20u);
    uint b=nee_output.Load(ti_at_pixel(second)+20u);
    if(b>a)selected=second;
    nee_output.Store(ti_at_pixel(selected)+20u,~0u);
#endif
    if(seed)p=selected;
    return seed || any(p!=selected);
#endif
}

#if TI_ORCA
#ifdef TI_ORCA_LEVELS
static const uint TI_FRAME_LEVELS=TI_ORCA_LEVELS;
#elif TI_ORCA_RECONSTRUCT
// Bound reuse to the finest cell and its immediate parent. Both
// have the fine normal bins. Probe directly instead of using a coarse mask.
static const uint TI_FRAME_LEVELS=2u;
#else
static const uint TI_FRAME_LEVELS=5u;
#endif

// Every matching cell has the same coarsest parent and material. A set
// bit only permits the normal lookup. The finer normal bins can straddle a
// coarser bin boundary, so normals must not participate in this test.
// Use bits 1..16 of the existing flags words. Bit 0 belongs to overflow.
uint2 ti_frame_mask(float3 position,uint material){
    float scale=asfloat(TI_RAW(18).w)/float(1u<<(TI_FRAME_LEVELS-1u));
    float3 parent=floor(position*scale);
    uint3 q=asuint(int3(clamp(parent,-2147483520.0f,2147483520.0f)));
    // Merge -1 and 0 conservatively if tiny negative values flush to zero.
    q+=q>>31u;
    uint code=ti_pcg(q.x*73856093u+q.y*19349663u+q.z*83492791u+material*399168013u);
    uint word=(code&(TI_RAW(18).z-1u))>>4u;
    return uint2(24u*word+20u,2u<<(code&15u));
}

// A bounded probe failure is a cache miss. Use independent hashes for the
// address and identity. Keep different materials and normal bins separate.
uint ti_frame_slot(float3 position,float3 n,uint material,uint level){
    float3 voxel=floor(position*(asfloat(TI_RAW(18).w)/float(1u<<level)));
    if(!all(abs(voxel)<2147483648.0f))return ~0u;
    uint3 q=asuint(int3(voxel));
    uint3 d=uint3(round(saturate(0.5f+0.5f*n)*(level<2u?4.0f:2.0f)));
    uint bin=d.x+5u*(d.y+5u*d.z)+level*125u+material*13727u;
    uint slot=ti_pcg(q.x*73856093u+q.y*19349663u+q.z*83492791u+bin*399168013u);
    uint tag=((q.x*9144239u)^(q.y*1877743u)^(q.z*1285373u)^(bin*729000067u))|1u;
    uint mask=TI_RAW(18).z-1u;
    [loop]for(uint j=0;j<6u;j++){
        uint a=24u*((slot+j)&mask);
        uint old;
#if TI_FRAME_SEED
        frame_grid.InterlockedCompareExchange(a,0u,tag,old);
        if(old==tag || old==0u)return a;
#else
        old=frame_grid.Load(a);
        if(old==tag)return a;
        if(old==0u)break;
#endif
    }
    return ~0u;
}

#if !TI_FRAME_SEED
bool ti_frame_lookup(float3 position,float3 normal,uint material,out float3 result){
    result=0;
#if !TI_ORCA_RECONSTRUCT
    uint2 cover=ti_frame_mask(position,material);
    if((frame_grid.Load(cover.x)&cover.y)==0u)return false;
#endif
    [loop]for(uint k=0;k<TI_FRAME_LEVELS;k++){
        uint a=ti_frame_slot(position,normal,material,k);
        if(a==~0u)continue;
        uint4 z=frame_grid.Load4(a+4u);
#if TI_TUNE_ORCA
        if(z.w>=TI_RAW(4).w && (frame_grid.Load(a+20u)&1u)==0u){
#else
        if(z.w>0u && (frame_grid.Load(a+20u)&1u)==0u){
#endif
            result=float3(z.xyz)/(float(z.w)*65536.0f);
            return true;
        }
    }
    return false;
}

#else
void ti_frame_insert(TiFrameVertex v,float3 radiance){
    // Only the suffix belongs to the cell. Reject overflow for the entire
    // cell rather than darkening HDR samples by clamping their energy.
    float3 rgb=(radiance-v.prefix)/v.throughput;
    bool overflow=!all(isfinite(rgb)) || any(rgb<0) || any(rgb>=65536.0f);
    uint3 add=overflow?uint3(0,0,0):uint3(round(65536.0f*rgb));
#if !TI_ORCA_RECONSTRUCT
    uint2 cover=ti_frame_mask(v.position,v.material);
    frame_grid.InterlockedOr(cover.x,cover.y);
#endif
    [loop]for(uint k=0;k<TI_FRAME_LEVELS;k++){
        uint a=ti_frame_slot(v.position,v.normal,v.material,k);
        if(a==~0u)continue;
        uint x,y,z;
        frame_grid.InterlockedAdd(a+4u,add.x,x);
        frame_grid.InterlockedAdd(a+8u,add.y,y);
        frame_grid.InterlockedAdd(a+12u,add.z,z);
        frame_grid.InterlockedAdd(a+16u,1u);
        if(overflow || any(uint3(x,y,z)>~add))frame_grid.InterlockedOr(a+20u,1u);
    }
}
#endif
#endif
