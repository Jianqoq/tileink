#include <metal_stdlib>
using namespace metal;
#define IMAGE texture2d<float,access::read>
#define FETCH(img,p) img.read(uint2(p))
#define MIX mix
#define TRANSFORM(m,v) ((m)*(v))
#define MOTION_TABLE device const uint4*
#define COL(t,i,k) as_type<float4>(t[(i)*5+(k)])
#define SLOT_WORD(t,i) t[(i)*5+4].x
#define OUTPUT texture2d<float,access::write>
float2 cloud_size(IMAGE img){return float2(img.get_width(),img.get_height());}
/* COMMON */
#define SAVE_FOG(dst,c,v) hdr_out.write(c,dst);column_out.write(v,dst)
kernel void integrate_fog(constant Params& params [[buffer(0)]],constant Medium& medium [[buffer(7)]],
    IMAGE sky_map [[texture(10)]],IMAGE shadow_map [[texture(11)]], IMAGE glow_map [[texture(5)]],
    OUTPUT hdr_out [[texture(4)]], OUTPUT column_out [[texture(8)]],uint2 p [[thread_position_in_grid]]){
/* COLUMN */
kernel void illuminate(constant Params& params [[buffer(0)]],
    IMAGE scene_map [[texture(1)]],
    IMAGE depth_map [[texture(2)]],
    IMAGE normal_map [[texture(3)]],
    IMAGE sky_map [[texture(10)]],
    IMAGE shadow_map [[texture(11)]],
    IMAGE waves_map [[texture(12)]],
    IMAGE mirror_map [[texture(13)]],
    IMAGE cloud_map [[texture(14)]],
    IMAGE ray_map [[texture(15)]],
    IMAGE glow_map [[texture(5)]],
    OUTPUT hdr_out [[texture(4)]],
    uint2 p [[thread_position_in_grid]]){
    if(any(p>=uint2(params.extent.xy)))return;
    hdr_out.write(scatter(int2(p),params,scene_map,depth_map,normal_map,sky_map,shadow_map,waves_map,mirror_map,cloud_map,ray_map,glow_map),p);
}
kernel void bright_rows(constant Params& params [[buffer(0)]],
    IMAGE scene_map [[texture(1)]],
    OUTPUT hdr_out [[texture(4)]],
    uint2 p [[thread_position_in_grid]]){
    if(any(p>=uint2(params.extent.xy)))return;
    hdr_out.write(highlight(int2(p),params,scene_map),p);
}
kernel void expose(constant Params& params [[buffer(0)]],
    IMAGE scene_map [[texture(1)]],
    IMAGE depth_map [[texture(2)]],
    IMAGE glow_map [[texture(5)]],
    OUTPUT final_out [[texture(6)]],
    uint2 p [[thread_position_in_grid]]){
    if(any(p>=uint2(params.extent.xy)))return;
    final_out.write(lens(int2(p),params,scene_map,depth_map,glow_map,float2(0,0)),p);
}
kernel void expose_motion(constant Params& params [[buffer(0)]],
    IMAGE scene_map [[texture(1)]],
    IMAGE depth_map [[texture(2)]],
    IMAGE glow_map [[texture(5)]],
    OUTPUT final_out [[texture(6)]],
    IMAGE id_map [[texture(7)]],
    MOTION_TABLE transforms [[buffer(8)]],
    IMAGE pose_delta [[texture(9)]],
    uint2 p [[thread_position_in_grid]]){
    if(any(p>=uint2(params.extent.xy)))return;
    final_out.write(lens(int2(p),params,scene_map,depth_map,glow_map,velocity(int2(p),params,depth_map,id_map,transforms,pose_delta)),p);
}
