
// GTAO [H3,H8]. Integrate the visible arc of a slice in the plane
// containing the view vector and the screen-space search direction.
// Polar angle runs from the view vector toward the projected tangent.
float arc_integral(float h,float nv,float nt){
    float sn,cs;
    sincos(h,sn,cs);
    return .5*(nv*sn*sn+nt*(h-sn*cs));
}
#if WITH_AO
float horizon_h(uint2 p,SurfaceH m,float3 x){
    if(OCC.x<=0)return 1;
    float3 v=toward_eye(x);
    float nv=max(0,dot(m.n,v));
    float radius=OCC.x;
    float px=radius/max(pixel_width(m.depth),1.e-6);
    float3 right=asfloat(TI_RAW(12)).xyz;
    float3 down=-asfloat(TI_RAW(13)).xyz;
    right=normalize(right);
    down=normalize(down);
    float open=0,possible=0;
    // Opposite halves of each slice are integrated separately. Fixed
    // quadrature prevents the screen-space term from becoming a noise source.
    const uint halves=24;
    uint steps=uint(clamp(ceil(px),1,24));
    [loop]for(uint i=0u;i<halves;++i){
        float2 dir=azimuth((float(i)+.5)/float(halves));
        float3 tangent=dir.x*right+dir.y*down;
        tangent=unit_h(tangent-v*dot(v,tangent),side_h(v));
        float nt=dot(m.n,tangent);
        float h0=.5*PI_H+atan2(nt,max(1e-6,nv));
        float limit=cos(h0);
        float horizon=limit;
        [loop]for(uint j=1;j<=steps;++j){
            float t=float(j)/steps;
            float distance_px=max(1.,t*lerp(1.,px,t));
            int2 q=int2(p)+int2(round(distance_px*dir));
            if(!inside_view(q))break;
            float4 hit=position_h(q);
            float3 delta=hit.xyz-x;
            float d2=dot(delta,delta);
            if(hit.w==0||d2>=radius*radius||d2<1.e-16)continue;
            float3 d=delta*rsqrt(d2);
            // Reconstructed points on one plane can differ by several ULPs
            // of the eye distance. Such a point is not a horizon sample.
            if(dot(delta,m.n)<=max(m.depth,1.)*8*1.1920929e-7)continue;
            float attenuation=1-smoothstep(.5,1.,sqrt(d2)/radius);
            horizon=max(horizon,lerp(limit,dot(d,v),attenuation));
        }
        open+=arc_integral(acos(clamp(horizon,-1.,1.)),nv,nt);
        possible+=arc_integral(h0,nv,nt);
    }
    return saturate(open/max(possible,1.e-6));
}
#endif

// Only search the key light's segment. Out-of-screen, invalid depths,
// rear faces and thin transparent surfaces cannot certify an opaque blocker.
float contact_h(uint2 p,SurfaceH m,float3 x){
    if(KEY_COLOR.w==0||OCC.y<=0||dot(KEY_AXIS.xyz,m.n)<=0)return 1;
    float3 to=x+KEY_AXIS.xyz*OCC.y;
    float4 a=project_h(float4(x,1),12u);
    float4 b=project_h(float4(to,1),12u);
    if(a.w<=0||b.w<=0)return 1;
    float2 travel=raster_h(b)-raster_h(a);
    float extent=max(abs(travel.x),abs(travel.y));
    uint count=uint(clamp(ceil(extent),1,64));
    [loop]for(uint i=1;i<=count;++i){
        float t=float(i)/count;
        int2 q=int2(p)+int2(round(travel*t));
        if(!inside_view(q))break;
        if(all(int2(p)==q))continue;
        float3 probe=lerp(x,to,t*a.w/lerp(b.w,a.w,t));
        float dz=depth_at(probe)-tag_h(q).w;
        if(dz<=0 || dz>OCC.z)continue;
        float3 hit=position_h(q).xyz;
        if(dot(hit-x,geom_h(p))<=pixel_width(m.depth)*.5)continue;
        if(surface_h(q).glass>0)continue;
        return smoothstep(.8,1.,t);
    }
    return 1;
}
float shadow_h(uint2 p,SurfaceH m,float3 x){
    float raw=TI_LOAD(sun,p).w;
    if(KEY_AXIS.w<=0)return raw;
    if(TI_LOAD(sun,p+uint2(0,SIZE.y)).z==0)return raw;
#if EXTERNAL
    if(in_nrd_range(m)){
        float sigma=TI_LOAD(hy_filtered,p).x;
        return saturate(sigma*sigma);
    }
#endif
    if(FILTERS.x==0u)return raw;
    float4 f=asfloat(TI_RAW(32));
    int r=int(f.x);
    float footprint=max(pixel_width(m.depth),1.e-8);
    float total=0,weight=0;
    float width=0;
    [loop]for(int y=-r;y<=r;++y){
        [loop]for(int xx=-r;xx<=r;++xx){
            int2 q=int2(p)+int2(xx,y);
            if(!inside_view(q))continue;
            float4 tag=tag_h(q);
            if(tag.w<=0||dot(m.n,tag.xyz)<f.y)continue;
            if(abs(dot(position_h(q).xyz-x,geom_h(p)))>footprint*f.z)continue;
            float v=TI_LOAD(sun,q).w;
            float blocker=TI_LOAD(sun,q+int2(0,SIZE.y)).x;
            if(v<1)width=max(width,blocker*tan(KEY_AXIS.w)/footprint);
            float w=exp(-f.w*(xx*xx+y*y)/max(1.,float(r*r)));
            total+=w*v;
            weight+=w;
        }
    }
    return weight>0 && width>=asfloat(FILTERS.w)?total/weight:raw;
}
void surface_shadows(uint2 p){
    SurfaceH m=surface_h(p);
    float4 result=1;
    if(m.depth>0){
        float3 x=position_h(p).xyz;
#if WITH_AO
        if(VIEW_ID==12u)result.x=horizon_h(p,m,x);
#endif
        result.y=contact_h(p,m,x);
        result.w=shadow_h(p,m,x);
        result.z=min(result.y,result.w);
    }
    dst[p]=result;
}
