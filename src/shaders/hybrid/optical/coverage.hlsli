// [H40] Decouple visibility from shading (Ragan-Kelley et al., 2011).
// Replay only the planar camera chain. The existing REBLUR result supplies
// colors for sample points with matching receivers on the same pane.
bool coverage_hit_h(float2 pixel,uint pane,out float4 receiver_hit,out float radius_sq){
    receiver_hit=0;
    radius_sq=0;
    PathH ray=new_path();
    float far_t;
    optical_ray_h(pixel,7u,ray.org,ray.dir,far_t);
    TiHit h;
    if(!ti_closest(ray.org,ray.dir,0,far_t,1u,h)||h.obj!=pane)return false;
    float footprint=pixel_width(depth_at(h.position));
    [loop]for(uint i=0u;i<=event_limit();++i){
        Boundary info;
        Patch hit=decode_hit(h,-ray.dir,footprint,i==0,info);
        if(i!=0&&!has_continuation(hit.m)){
            receiver_hit=float4(hit.x,coverage_receiver_key_h(h.obj,ray.medium.depth>0));
            float radius=2*pixel_width(hit.m.depth);
            float cosine=abs(dot(hit.ng,ray.dir));
            radius_sq=radius*radius/max(.0625,cosine*cosine);
            return hit.m.depth>0;
        }
        if(!psr_interface_h(hit,info))return false;
        TiInterface face=interface_h(hit,info,ray.medium,1u);
        LobesH lobes=interface_lobes_h(hit,face,hit.m.n);
        bool transmit=any(lobes.transmission>0);
        if(i==0&&(!transmit||face.op!=1u))return false;
        if(transmit&&(face.op==3u||(face.op==1u&&ray.medium.depth>0)))return false;
        if(!continue_path(ray,hit,lobes,transmit))return false;
        if(!scene_cast(ray,h))return false;
    }
    return false;
}

bool coverage_color_h(int2 q,uint pane,float4 hit,float radius_sq,out float3 color,out float dist){
    color=0;
    dist=0;
    if(!inside_view(q))return false;
    float4 tap=TI_LOAD(coverage_receivers,q);
    if(tap.w!=hit.w||uint(receiver(uint2(q),1u).x)!=pane)return false;
    float3 delta=tap.xyz-hit.xyz;
    dist=dot(delta,delta);
    if(dist>radius_sq)return false;
    color=sane(TI_LOAD(hdr,q).rgb);
    return true;
}

bool coverage_sample_h(uint2 p,uint pane,float2 offset,out float3 color){
    float2 grid=float2(p)+AA_OFFSETS.xy+offset;
    float4 hit;
    float radius_sq;
    color=0;
    if(!coverage_hit_h(grid+.5,pane,hit,radius_sq))return false;
    int2 base=int2(floor(grid));
    float2 fraction=frac(grid);
    float total=0;
    [unroll]for(uint i=0u;i<4u;++i){
        int2 corner=int2(i&1u,i>>1u);
        float2 w=lerp(1-fraction,fraction,corner);
        float3 tap;
        float distance;
        if(coverage_color_h(base+corner,pane,hit,radius_sq,tap,distance)){
            color+=tap*w.x*w.y;
            total+=w.x*w.y;
        }
    }
    if(total>0){
        color/=total;
        return true;
    }
    // A very small component can miss the four shading positions. Reuse
    // its nearest compatible shaded point only within the local footprint.
    float nearest=INF_H;
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            float3 tap;
            float distance;
            if(coverage_color_h(int2(p)+int2(x,y),pane,hit,radius_sq,tap,distance)&&distance<nearest){
                nearest=distance;
                color=tap;
            }
        }
    }
    return nearest<INF_H;
}

float3 resolve_coverage_h(uint2 p){
    uint pane=uint(receiver(p,1u).x);
    // A fixed rotated four-sample pattern covers the unjittered pixel.
    const float2 offsets[4]={float2(-3,-1)/8,float2(1,-3)/8,float2(3,1)/8,float2(-1,3)/8};
    float3 sum=0;
    [loop]for(uint i=0u;i<4u;++i){
        float3 color;
        if(!coverage_sample_h(p,pane,offsets[i],color))return sane(TI_LOAD(hdr,p).rgb);
        sum+=color;
    }
    return sum*.25;
}
