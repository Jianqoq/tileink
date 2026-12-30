
// Freeman, Sannikov & Pitt-Francis, Split Radiance Cascades, §§4–6
// [H1,H9]. World-space LOD is distinct from the angular/distance level.
#define RC_METRIC asfloat(TI_RAW(23))
#define RC_STORAGE TI_RAW(30)
#define RC_TILE TI_RAW(31)
#define RC_COUNT RC_TILE.z
#define RC_LEVEL settings.features.x
static const uint NO_PROBE=~0u;
uint4 level_info(uint layer){return TI_RAW(24u+layer);}
uint number_at(uint layer){return 16u+layer*16u;}
uint descriptor_at(uint layer,uint probe){return level_info(layer).z+probe*16u;}
uint bin_at(uint layer,uint probe,uint angle){
    uint4 cfg=level_info(layer);
    return cfg.z+cfg.x*16u+32u*(cfg.y*probe+angle);
}
uint result_at(uint layer,uint probe,uint angle){
    return bin_at(layer,probe,layer==0?angle:4u*angle)+16u;
}
uint ticket_at(uint2 p){return RC_STORAGE.w+pixel_index(p)*8u;}
uint field_at(uint probe,uint2 texel){
    return RC_STORAGE.z+16u*(probe*64u+texel.y*8u+texel.x);
}
uint probe_meta_at(uint probe){return RC_STORAGE.z+1024u*RC_TILE.w+48u*probe;}
uint task_h(uint2 p){return p.x+256u*p.y;}
struct ScaleH { uint lod; float blend; };
ScaleH scales_h(float3 pos,float3 face){
    // H26. Projected area of one pixel on the receiver's tangent plane.
    // Oblique surfaces need more world area per pixel. Keep the same
    // angular/distance hierarchy and the same blend between spatial LODs.
    float depth=EYE.w>0?depth_at(pos):1;
    float3 delta=EYE.w>0?EYE.xyz-pos:EYE.xyz;
    float projected=abs(dot(face,delta));
    float size=depth*sqrt(depth/max(projected,1.e-12));
    float t=log2(max(1.e-20,size*RC_METRIC.y/RC_METRIC.x));
    ScaleH s;
    s.lod=uint(clamp(ceil(t),0,30));
    s.blend=saturate((exp2(t-float(s.lod))-RC_METRIC.w)/(1-RC_METRIC.w));
    return s;
}
float cell_width(uint lod,uint layer){return RC_METRIC.x*exp2(float(lod+layer));}
int3 locate_cell(float3 x,uint lod,uint layer){return int3(floor(x/cell_width(lod,layer)));}
float3 cell_center(int3 cell,uint lod,uint layer){return (float3(cell)+.5)*cell_width(lod,layer);}
uint hash_cell(int3 xyz,uint lod){
    uint3 w=asuint(xyz);
    return mix_h(mix_h(w.x)^mix_h(w.y+0x632be5abu)^mix_h(w.z+0x85157af5u)^lod);
}
uint base_angle(uint2 coord){
    return coord.y*RC_TILE.x+coord.x;
}
uint child_code(uint2 coord,uint level){
    // The low 2*level bits are the Morton position inside one base bin.
    uint code=base_angle(coord>>level);
    for(uint i=level;i>0;--i){
        uint2 q=(coord>>(i-1u))&1u;
        code=(code<<2u)|q.x|(q.y<<1u);
    }
    return code;
}
float3 decode_sphere(float2 uv){
    float z=uv.y*2-1;
    return float3(sqrt(saturate(1-z*z))*azimuth(uv.x),z);
}
float2 encode_sphere(float3 d){
    return float2(frac(atan2(d.y,d.x)/TAU_H),saturate(.5*d.z+.5));
}
uint quantize_h(float3 d,uint layer){
    uint2 dims=RC_TILE.xy<<layer;
    return child_code(min(dims-1u,uint2(encode_sphere(d)*float2(dims))),layer);
}
#if HAVE_HITS
// Keys identify immutable screen records for the current dispatch. A
// collision always compares the full signed cell and LOD, never the hash.
// Readers use the physical index only after a dispatch boundary.
uint2 owner_pixel(uint tag){return pixel_at((tag&0x7fffffffu)-1u);}
void owner_key(uint tag,uint layer,out int3 cell,out uint lod){
    float3 world=position_h(owner_pixel(tag)).xyz;
    lod=scales_h(world,geom_h(owner_pixel(tag))).lod+(tag>>31u);
    cell=locate_cell(world,lod,layer);
}
bool same_cell(uint tag,int3 xyz,uint lod,uint layer){
    int3 other;uint other_lod;
    owner_key(tag,layer,other,other_lod);
    return all(other==xyz)&&lod==other_lod;
}
uint physical(uint bucket){
    if(bucket==NO_PROBE)return NO_PROBE;
    return path_state.Load(bucket+4u)-1u;
}
uint find_h(int3 xyz,uint lod,uint layer){
    uint4 desc=level_info(layer);
    uint slots=4u*desc.x;
    uint hash=hash_cell(xyz,lod);
    [loop]for(uint step=0;step<slots;step++){
        uint entry=desc.w+16u*((hash+step)&(slots-1u));
        uint tag=path_state.Load(entry);
        if(tag==0)return NO_PROBE;
        if(same_cell(tag,xyz,lod,layer))return physical(entry);
    }
    return NO_PROBE;
}
float3 corner_weight(uint i,float3 uvw){
    return float3((i&1u)?uvw.x:1-uvw.x,(i&2u)?uvw.y:1-uvw.y,(i&4u)?uvw.z:1-uvw.z);
}
int3 corner_index(uint i){
    return int3(i&1u,(i>>1u)&1u,(i>>2u)&1u);
}
#endif
#if STAGE_trace_sample || STAGE_scatter_sample
static const uint DENSE_PROBE_STRIDE=4u;
// Algorithm 3. One common Cranley shift for the complete hierarchical
// sequence. No independent random rotation per pixel or per probe.
float3 direction_h(uint2 p,float3 n){
    uint2 ticket=path_state.Load2(ticket_at(p));
    uint id=physical(ticket.x);
    uint sequence=pixel_index(p);
    if(id!=NO_PROBE)sequence=frame_grid.Load(descriptor_at(0,id)+12u)+ticket.y;
    float2 rotation=r2(FRAME_NO+settings.options.x);
    float3 d=decode_sphere(frac(r2(sequence)+rotation));
    return dot(d,n)<0?-d:d;
}
#endif
