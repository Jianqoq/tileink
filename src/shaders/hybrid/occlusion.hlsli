// The horizon integral is evaluated analytically in each camera slice.
// Integrate (a*cos(t) + b*sin(t))*sin(t) over the visible normal hemisphere.
float hy_arc(float a,float b,float upper){
    float x=min(upper,clamp(atan2(b,max(a,1.e-7f))+HY_PI*0.5f,0,HY_PI));
    float s,c;sincos(2*x,s,c);
    return max(0,0.25f*(a*(1-c)+b*(2*x-s)));
}
float hy_gtao(uint2 p,float3 pos,HySurface m,float radius){
    float width=hy_pixel_width(m.depth);
    float pixels=radius/max(1e-6f,width);
    if(pixels<1 || !any(hy_diffuse(m)>0))return 1;
    float3 view=normalize(HY_CAMERA-pos);
    float a=saturate(dot(m.n,view));
    // Match the reconstruction footprint. The mapping has determinant -4
    // and is invertible for every odd span. When filtering is disabled,
    // retain the default sampling pattern for comparison.
    uint span=HY_AO_HALF==0 ? 5u : 2u*uint(HY_AO_HALF)+1u;
    uint2 strata=(2u*p.x+uint2(1u,span-1u)*p.y)%span;
    float2 phase=(float2(span*strata+strata.yx)+0.5f)/float(span*span);
    const uint slices=3u,steps=8u;
    float open=0,visible=0;
    float3 dx=float3(asfloat(TI_RAW(7u).x),asfloat(TI_RAW(8u).x),asfloat(TI_RAW(9u).x))/HY_SIZE.x;
    float3 dy=-float3(asfloat(TI_RAW(7u).y),asfloat(TI_RAW(8u).y),asfloat(TI_RAW(9u).y))/HY_SIZE.y;
    [loop]for(uint i=0;i<slices;i++){
        float s,c;sincos((i+phase.x)*(HY_PI/slices),s,c);
        float3 v=c*dx+s*dy;
        float3 tangent=hy_unit(v-view*dot(view,v),hy_axis(view));
        [unroll]for(int side=-1;side<=1;side+=2){
            float b=side*dot(m.n,tangent);
            float start=-b*rsqrt(max(1.e-10f,a*a+b*b));
            float horizon=start;
            float offset=frac(phase.y+0.618033989f*i+(side>0?0.5f:0));
            [loop]for(uint j=0;j<steps;j++){
                float t=(j+offset)/steps;
                // Blend linear and quadratic spacing. Pure quadratic
                // leaves long gaps in the outer part of a grazing slice.
                float distance=lerp(1.0f,pixels,0.5f*t*(1+t));
                float2 q=round(float2(p)+side*float2(c,s)*distance);
                if(!hy_inside(q))break;
                float4 hit=TI_LOAD(receivers,hy_plane(uint2(q),3u));
                if(hit.w==0)continue;
                float3 delta=hit.xyz-pos;
                float d2=dot(delta,delta);
                // Rounding the tap to a texel center changes its azimuth.
                // A coplanar point never raises the geometric horizon.
                if(!(d2>0 && d2<radius*radius) || dot(delta,m.g)<=width*0.001f)continue;
                float cosine=clamp(dot(delta,view)*rsqrt(d2),-1,1);
                float fade=saturate(2*(1-d2/(radius*radius)));
                horizon=max(horizon,lerp(start,cosine,fade));
            }
            open+=hy_arc(a,b,HY_PI);
            visible+=hy_arc(a,b,acos(clamp(horizon,-1,1)));
        }
    }
    return open>1.e-5f?saturate(visible/open):1;
}
// A local contact cannot replace missing world geometry. Stop on leaving
// the view; depth breaks further away than the thickness prove no contact.
float hy_contact(uint2 p,float3 pos,HySurface m,float len,float thickness) {
    if(len<=0 || !any(HY_RADIANCE>0) || dot(m.g,HY_SUN.xyz)<=0)return 1;
    float bias=max(1.e-6f,hy_pixel_width(m.depth)*0.25f);
    [loop]for(uint i=1;i<=12;i++){
        float t=len*float(i)/12;
        float4 clip=hy_project(12u,pos+HY_SUN.xyz*t);
        float2 q=hy_pixel(clip);
        if(clip.w<=0 || !hy_inside(q))break;
        uint2 at=uint2(q+0.5f);
        if(all(at==p))continue;
        float depth=TI_LOAD(gbuf,at).w;
        float dz=clip.w-depth;
        if(depth>0 && dz>bias && dz<thickness){
            float4 hit=TI_LOAD(receivers,hy_plane(at,3u));
            if(dot(hit.xyz-pos,m.g)>bias)return smoothstep(0.75f,1,float(i)/12);
        }
    }
    return 1;
}
#if !HY_FILTERED
float hy_key_filter(uint2 p,HySurface m,float3 origin,float vis){
    if(TI_RAW(23u).x!=1u || HY_SUN.w<=0)return vis;
    float width=hy_pixel_width(m.depth);
    float4 kernel=HY_SHADOW_KERNEL;
    int limit=int(kernel.x);
    float distance=TI_LOAD(sunlight,hy_plane(p,1u)).w;
    if(distance<=0)return vis;
    // A clear ray has no blocker distance. Estimate one from blockers
    // on this receiver, then normalize over *all* its valid rays. Skipping
    // clear-clear pairs selectively removes light from the lit edge.
    if(distance==HY_INF){
        [loop]for(int y=-limit;y<=limit;y++){
            [loop]for(int x=-limit;x<=limit;x++){
                int2 q=int2(p)+int2(x,y);
                if(any(q<0) || any(q>=int2(HY_SIZE)))continue;
                float t=TI_LOAD(sunlight,hy_plane(uint2(q),1u)).w;
                if(t>0 && t<distance && hy_receiver_weight(m,origin,uint2(q),width,kernel)>0)
                    distance=t;
            }
        }
        if(distance==HY_INF)return vis;
    }
    float radius=min(kernel.x,distance*asfloat(TI_RAW(4u).w)/max(width,1e-6f));
    if(radius<HY_MIN_PENUMBRA)return vis;
    float sum=vis,weight=1;
    [loop]for(int y=-limit;y<=limit;y++){
        [loop]for(int x=-limit;x<=limit;x++){
            int2 q=int2(p)+int2(x,y);
            if((x==0&&y==0) || any(q<0) || any(q>=int2(HY_SIZE)))continue;
            if(TI_LOAD(sunlight,hy_plane(uint2(q),1u)).w<=0)continue;
            float w=hy_receiver_weight(m,origin,uint2(q),width,kernel)*exp2(-kernel.w*float(x*x+y*y)/(radius*radius));
            sum+=TI_LOAD(sunlight,uint2(q)).a*w;
            weight+=w;
        }
    }
    return sum/weight;
}
#endif
void hy_ambient(uint2 p){
    HySurface m=hy_load(gbuf,p);
    float4 r=asfloat(TI_RAW(5u));
    float ao=1,contact=1,vis=TI_LOAD(sunlight,p).w;
    if(m.live>0) {
        float3 origin=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        ao=hy_gtao(p,origin,m,r.x);
        contact=hy_contact(p,origin,m,r.y,r.z);
#if HY_FILTERED
        // Apply the coverage of transmitting layers to the reconstructed
        // binary shadow. Only an opaque hit belongs to the binary mask.
        float filtered=TI_LOAD(hy_filtered,p).x;
        if(m.depth<HY_NRD_RANGE && isfinite(filtered))
            vis=saturate(filtered*filtered)*(vis>0 ? vis : 1);
#else
        vis=hy_key_filter(p,m,origin,vis);
#endif
    }
    TI_STORE(p,float4(ao,contact,min(vis,contact),any(hy_diffuse(m)>0)?1:0));
}
