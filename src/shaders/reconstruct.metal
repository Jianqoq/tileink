#include <metal_stdlib>
using namespace metal;
#define FEATURE_REF thread float4&
#define IMAGE texture2d<float,access::read>
#define FETCH(img,p) img.read(uint2(p))
#define MIX mix
#define TRANSFORM(m,v) ((m)*(v))
#define MOTION_TABLE device const uint4*
#define COL(t,i,k) as_type<float4>(t[(i)*5+(k)])
#define PREVIOUS_SLOT(t,i) t[(i)*5+4].x
/* COMMON */
#define OUTPUT texture2d<float,access::write>
#define BOUNDS int2 dims=int2(params.extent.xy); if(any(p>=params.extent.xy))return
kernel void spatial(constant Params& params [[buffer(0)]],IMAGE current_map [[texture(1)]],
    OUTPUT spatial_out [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    BOUNDS;
    spatial_out.write(fxaa(current_map,int2(p),dims),p);
}
kernel void detect_edges(constant Params& params [[buffer(0)]], IMAGE current_map [[texture(1)]],
    OUTPUT edge_out [[texture(2)]], uint2 p [[thread_position_in_grid]]){
    BOUNDS;
    edge_out.write(edge_mask(current_map,int2(p),dims),p);
}
kernel void calculate_weights(constant Params& params [[buffer(0)]], IMAGE edge_map [[texture(2)]],
    IMAGE lookup_map [[texture(3)]], OUTPUT weight_out [[texture(4)]], uint2 p [[thread_position_in_grid]]){
    BOUNDS;
    weight_out.write(blend_weights(edge_map,lookup_map,int2(p),dims),p);
}
kernel void blend_neighbors(constant Params& params [[buffer(0)]], IMAGE current_map [[texture(1)]],
    IMAGE weight_map [[texture(4)]], OUTPUT blend_out [[texture(5)]], uint2 p [[thread_position_in_grid]]){
    BOUNDS;
    blend_out.write(neighborhood(current_map,weight_map,int2(p),dims),p);
}
kernel void temporal(constant Params& params [[buffer(0)]], IMAGE current_map [[texture(1)]],
    IMAGE depth_map [[texture(2)]], IMAGE history_map [[texture(3)]], IMAGE prior_depth [[texture(4)]],
    IMAGE object_map [[texture(5)]], IMAGE prior_objects [[texture(6)]], MOTION_TABLE transforms [[buffer(7)]],
    IMAGE prior_features [[texture(10)]], OUTPUT features_out [[texture(11)]],
    IMAGE pose_delta [[texture(9)]], OUTPUT temporal_out [[texture(8)]],uint2 p [[thread_position_in_grid]]){
    BOUNDS;
    float4 features,link;
    temporal_out.write(temporal_sample(int2(p),params,current_map,depth_map,history_map,prior_depth,object_map,prior_objects,transforms,pose_delta,prior_features,features,link),p);
    if(params.extent.z!=0u||all(p==0u))features_out.write(features,p);
}

#define DETAIL_OUT OUTPUT
#define STORE_DETAIL(tex,pos,val) tex.write(val,uint2(pos))
/* DETAIL */
kernel void temporal_detail(
    IMAGE detail_history [[texture(12)]], OUTPUT detail_out [[texture(13)]], OUTPUT native_out [[texture(14)]],
    constant Params& params [[buffer(0)]], IMAGE current_map [[texture(1)]],
    IMAGE depth_map [[texture(2)]], IMAGE history_map [[texture(3)]], IMAGE prior_depth [[texture(4)]],
    IMAGE object_map [[texture(5)]], IMAGE prior_objects [[texture(6)]], MOTION_TABLE transforms [[buffer(7)]],
    IMAGE prior_features [[texture(10)]], OUTPUT features_out [[texture(11)]],
    IMAGE pose_delta [[texture(9)]], OUTPUT temporal_out [[texture(8)]],uint2 p [[thread_position_in_grid]]){
    BOUNDS;
    float4 features,link;
    float4 base=temporal_sample(int2(p),params,current_map,depth_map,history_map,prior_depth,object_map,prior_objects,transforms,pose_delta,prior_features,features,link);
    native_out.write(base,p);
    int2 dim=int2(temporal_out.get_width(),temporal_out.get_height());
    detail_resolve(int2(p),params,current_map,history_map,detail_history,detail_out,temporal_out,dim,base,link);
    if(params.extent.z!=0u||all(p==0u))features_out.write(features,p);
}
