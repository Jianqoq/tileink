
// [H1,H9,H13] Top-down sum J + beta * L. Only observed directional
// intervals participate. A sampled zero is black, an empty slot is missing.
#if STAGE_merge_cones
float4 parent_radiance(float3 x,uint lod,uint layer,uint direction){
    float3 g=x/cell_width(lod,layer)-.5;
    int3 root=int3(floor(g));
    float4 r=0;
    float support=0;
    [loop]for(uint i=0;i<8;++i){
        int3 cell=root+corner_index(i);
        uint parent=find_h(cell,lod,layer);
        if(parent==NO_PROBE)continue;
        float4 value=asfloat(frame_grid.Load4(result_at(layer,parent,direction)));
        if(value.w<=0)continue;
        float3 w=corner_weight(i,frac(g));
        float tap=w.x*w.y*w.z;
        r+=value*tap;
        support+=tap;
    }
    return support>0?r/support:0;
}
void merge_cones(uint2 p){
    uint level=RC_LEVEL;
    uint4 cfg=level_info(level);
    uint fan=level==0u?1u:4u;
    uint slot=task_h(p);
    uint id=slot/(cfg.y/fan);
    if(id>=min(cfg.x,path_state.Load(number_at(level))))return;
    uint cone=slot%(cfg.y/fan);
    uint owner=frame_grid.Load(descriptor_at(level,id));
    uint lod;int3 cell;
    owner_key(owner,level,cell,lod);
    float3 x=cell_center(cell,lod,level);
    float4 group=0;
    [loop]for(uint j=0;j<fan;++j){
        uint theta=fan*cone+j;
        uint start=bin_at(level,id,theta);
        uint4 stats=frame_grid.Load4(start);
        if(stats.w==0u)continue;
        uint clear_count=frame_grid.Load(start+16u);
        float4 bin=float4(asfloat(stats.xyz),float(stats.w-clear_count));
        if(clear_count!=0u && level+1u<RC_COUNT){
            float4 far_field=parent_radiance(x,lod,level+1u,theta);
            bin+=float(clear_count)*far_field;
        }
        group+=bin/float(stats.w);
    }
    // Each task owns its entire quartet. Reclaim the first beta count
    // only after reduction. No other task reads these four counts.
    // Each child covers an equal share of the solid angle. Preserve the
    // observed share up the hierarchy. A single valid child cannot stand
    // in for the whole quartet. Final irradiance normalizes once [H68].
    group/=float(fan);
    frame_grid.Store4(result_at(level,id,cone),asuint(group));
}
#endif

float2 oct_fold(float2 uv){
    float2 sign_pair=float2(uv.x<0?-1:1,uv.y<0?-1:1);
    return (1-abs(uv.yx))*sign_pair;
}
float3 oct_decode(float2 coord){
    float2 p=coord*2-1;
    float3 n=float3(p,1-abs(p.x)-abs(p.y));
    if(n.z<0)n.xy=oct_fold(p);
    return normalize(n);
}
float2 oct_encode(float3 n){
    n/=dot(abs(n),1);
    return .5+.5*(n.z>=0?n.xy:oct_fold(n.xy));
}
#if STAGE_integrate_normals
#if PROBE_HISTORY
uint prior_probe(int3 cell,uint lod){
    uint4 desc=level_info(0);
    uint count=desc.x*4u;
    uint hash=hash_cell(cell,lod);
    [loop]for(uint i=0u;i<count;++i){
        uint bucket=desc.w+16u*((hash+i)&(count-1u));
        uint2 entry=prior_probes.Load2(bucket);
        if(entry.x==0u)break;
        uint id=entry.y-1u;
        if(id<desc.x && all(prior_probes.Load4(probe_meta_at(id))==uint4(asuint(cell),lod)))return id;
    }
    return NO_PROBE;
}
#endif

// The octahedron's four seams reverse orientation. Evaluate the mirrored
// border texels in the same launch, without inter-group reads.
uint2 oct_interior(uint2 i){
    if(i.x==0||i.x==7)i=uint2(i.x==0?1:6,7-i.y);
    if(i.y==0||i.y==7)i=uint2(7-i.x,i.y==0?1:6);
    return i;
}
float cosine_integral(float2 uv,float3 n){
    float2 size=RC_TILE.xy;
    if(RC_TILE.y>1)return saturate(dot(n,decode_sphere((uv+.5)/size)));
    // With one latitude row all bin centers are on the equator. Integrate
    // the four subcells, including both hemispheres, in this degenerate case.
    float sum=0;
    [unroll]for(uint i=0;i<4;++i){
        float2 sub=.25+.5*float2(i&1u,i>>1u);
        sum+=saturate(dot(n,decode_sphere((uv+sub)/size)));
    }
    return .25*sum;
}
void integrate_normals(uint2 p){
    uint k=task_h(p);
    uint id=k/64u;
    if(id>=min(level_info(0).x,path_state.Load(number_at(0))))return;
    uint2 texel=uint2(k%8u,(k/8u)%8u);
    float3 n=oct_decode((float2(oct_interior(texel))-.5)/6.);
    float4 outgoing=0;
    [loop]for(uint i=0u;i<level_info(0).y;++i){
        float4 L=asfloat(frame_grid.Load4(result_at(0,id,i)));
        float2 bin=float2(i%RC_TILE.x,i/RC_TILE.x);
        outgoing+=L*cosine_integral(bin,n);
    }
    uint owner=frame_grid.Load(descriptor_at(0,id));
    uint2 pixel=owner_pixel(owner);
    int3 cell;
    uint lod;
    owner_key(owner,0,cell,lod);
    float3 origin=position_h(pixel).xyz;
    float3 surface=geom_h(pixel);
    uint age=1u;
#if PROBE_HISTORY
    // H69. Combine prior samples of the same world probe before spatial
    // interpolation. The plane test rejects other surfaces in the cell.
    uint prior=prior_probe(cell,lod);
    if(prior!=NO_PROBE){
        uint address=probe_meta_at(prior);
        uint4 record=prior_probes.Load4(address+16u);
        // At a fixed eye the cell still samples the same visible
        // surfaces. Its first arriving lane can change with jitter.
        bool compatible=TI_RAW(6u).z!=0u;
        if(!compatible){
            float3 old_surface=asfloat(prior_probes.Load3(address+32u));
            float3 delta=asfloat(record.xyz)-origin;
            float footprint=max(1.e-6,min(pixel_width(depth_at(origin)),.25*cell_width(lod,0u)));
            float band=max(footprint,abs(dot(surface-old_surface,delta)));
            compatible=dot(surface,old_surface)>0 && abs(dot(surface,delta))<=band &&
                       abs(dot(old_surface,delta))<=band;
        }
        if(compatible){
            age=min(32u,record.w+1u);
            float4 previous=asfloat(prior_probes.Load4(field_at(prior,texel)));
            outgoing=lerp(previous,outgoing,rcp(float(age)));
        }
    }
#endif
    if((k&63u)==0u){
        uint address=probe_meta_at(id);
        path_state.Store4(address,uint4(asuint(cell),lod));
        path_state.Store4(address+16u,uint4(asuint(origin),age));
        path_state.Store4(address+32u,asuint(float4(surface,0)));
    }
    path_state.Store4(field_at(id,texel),asuint(outgoing));
}
#endif
#if STAGE_read_irradiance
float4 sample_oct(uint id,float2 coords){
    uint2 uv=uint2(floor(coords));
    float2 f=frac(coords);
    uint pos=field_at(id,uv);
    float4 top=lerp(asfloat(path_state.Load4(pos)),asfloat(path_state.Load4(pos+16u)),f.x);
    float4 bottom=lerp(asfloat(path_state.Load4(pos+128u)),asfloat(path_state.Load4(pos+144u)),f.x);
    return lerp(top,bottom,f.y);
}
// Probe interpolation must not reintroduce a surface behind the receiver.
// Use the actual emission point, not the cell center, for the tangent
// plane test. On curved geometry allow the support implied by both normals.
// See H14 for the visibility issue, this is not a DDGI moment estimator.
float4 irradiance_h(float3 x,float3 face,float footprint,uint lod,float2 coords){
    float3 g=x/cell_width(lod,0)-.5;
    int3 root=int3(floor(g));
    float4 result=0;
    [loop]for(uint i=0u;i<8u;++i){
        int3 cell=root+corner_index(i);
        uint id=find_h(cell,lod,0);
        if(id==NO_PROBE)continue;
        float3 w=corner_weight(i,frac(g));
        uint2 origin=owner_pixel(frame_grid.Load(descriptor_at(0u,id)));
        float3 delta=position_h(origin).xyz-x;
        float3 other=geom_h(origin);
        float gap=abs(dot(face,delta));
        float band=max(footprint,abs(dot(face-other,delta)));
        float plane=1-smoothstep(band,2*band,gap);
        result+=sample_oct(id,coords)*(w.x*w.y*w.z*plane);
    }
    return result;
}
void read_irradiance(uint2 p){
    float4 pos=position_h(p);
    float3 n=tag_h(p).xyz;
    if(pos.w==0||dot(n,n)<.5){
        dst[p]=0;
        return;
    }
    ScaleH scale=scales_h(pos.xyz,geom_h(p));
    float2 uv=oct_encode(n)*6+.5;
    float footprint=max(1.e-6,min(pixel_width(tag_h(p).w),.25*cell_width(scale.lod,0u)));
    float3 face=geom_h(p);
    float4 result=irradiance_h(pos.xyz,face,footprint,scale.lod,uv);
    if(scale.blend>0)result=lerp(result,irradiance_h(pos.xyz,face,footprint,scale.lod+1u,uv),scale.blend);
    dst[p]=float4(result.w>0?result.xyz/result.w:0,1);
}
#endif
