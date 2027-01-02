#ifndef TI_MESH
#define TI_MESH(slot) mesh_buffers[NonUniformResourceIndex(slot)]
#endif
float3 safe_unit(float3 v,float3 fallback){
    float d=dot(v,v);
    return d>1e-20f && isfinite(d)?v*rsqrt(d):fallback;
}
// Shared by the primary reconstruction and the resident path queries.
#ifdef TI_PATH_SURFACE
void ti_attributes(inout TiHit hit,bool rebuild,float3 view,float diameter,inout TiFootprint footprint,
                   out float3 dn[2],out float3 departure,out float4 result[9]){
    float4 id=float4(float(hit.obj),float(hit.prim),hit.uv);
    float3 vertex_n[3];
#else
void ti_attributes(float4 id,float3 g,uint2 p,float3 view,float diameter,out float4 result[9]){
#endif
    [unroll]for(uint k=0;k<9;k++)result[k]=0;
#if defined(TI_PATH_SURFACE) && TI_ANCHOR_IN_SHADING
    // The material fetch also owns the geometric hit in this path. Retain
    // integer identities, including primitive indices above the FP32 limit.
    uint object_index=hit.obj,primitive_index=hit.prim;
#else
    uint object_index=uint(id.x),primitive_index=uint(id.y);
#endif
    uint addr=16+80*object_index;
    float4 info=asfloat(objects.Load4(addr));
#if TI_TRANSLATION_ONLY_GEOMETRY && defined(TI_PATH_SURFACE)
    // The host has verified the linear part of every instance transform.
    // Local edges and normals already have the correct world orientation.
    const float3x3 m=float3x3(1,0,0,0,1,0,0,0,1);
#else
    float3x3 m=float3x3(asfloat(objects.Load3(addr+16)),asfloat(objects.Load3(addr+32)),asfloat(objects.Load3(addr+48)));
#endif
    float3 t=float3(asfloat(objects.Load(addr+28)),asfloat(objects.Load(addr+44)),asfloat(objects.Load(addr+60)));
    uint slot=uint(info.x)*3;
#ifdef TI_BASIC_VERTEX
    const uint stride=32;
#else
    uint stride=uint(abs(info.w))&255u;
#endif
    uint3 tri;
#if TI_REUSE_EDGES
    if(!rebuild)tri=hit.vertices;
    else
#endif
    tri=TI_MESH(slot+1).Load3(12*primitive_index);
    uint stream=info.w<0?slot+2:slot;
    // Negative layouts carry the bind stride and an optional tangent bit.
#if TI_UNIFORM_POSE_STRIDE
    const uint vertex_stride=32;
#else
    uint vertex_stride=info.w<0?(info.w<-255?48u:32u):stride;
#endif
    float3 x[3],n=0;
    float4 tangent=0,uv[3],other[3],color[3];
    float3 w=float3(1-id.z-id.w,id.zw);
    [unroll] for(uint i=0;i<3;i++){
        uint base=stride*tri[i],v=vertex_stride*tri[i];
#if TI_REUSE_EDGES
        if(!rebuild)x[i]=0;
        else
#endif
        x[i]=asfloat(TI_MESH(stream).Load3(v));
        float3 ni=asfloat(TI_MESH(stream).Load3(v+(info.w<0?16:12)));
        n+=w[i]*ni;
#ifdef TI_PATH_SURFACE
        vertex_n[i]=ni;
#endif
#if TI_SINGLE_CUTOUT
        // Reuse coverage's indexed UV0 corners for base color. Unmasked
        // meshes may have arbitrary UVs. An all-zero pattern still carries
        // the validity bit above the 24 UV bits.
        uint corners=objects.Load(addr+76u);
        uint shift=6u*(uint(id.y)&3u)+2u*i;
        if(corners==0u)
#endif
            uv[i]=float4(asfloat(TI_MESH(slot).Load2(base+24)),0,0);
#if TI_SINGLE_CUTOUT
        else uv[i]=float4(float2((corners>>uint2(shift,shift+1u))&1u),0,0);
#endif
        other[i]=0;
#ifndef TI_BASIC_VERTEX
        if(stride>32){
            if(vertex_stride!=32u)tangent+=w[i]*asfloat(TI_MESH(stream).Load4(v+32));
            color[i]=asfloat(TI_MESH(slot).Load4(base+48));
            uv[i].zw=asfloat(TI_MESH(slot).Load2(base+64));
            other[i]=asfloat(TI_MESH(slot).Load4(base+72));
        }else
#endif
        color[i]=1;
        result[3]+=uv[i]*w[i]; result[4]+=other[i]*w[i];
    }
    // Interpolate differences so constant color and opacity remain exact.
    // A rounded sum of three weights can drop 1 to the preceding half.
    precise float4 rgba=color[0]+id.z*(color[1]-color[0])+id.w*(color[2]-color[0]);
    result[2]=rgba;
#if TI_REUSE_EDGES
    float3 e=hit.edge0,f=hit.edge1;
    if(rebuild){e=mul(m,x[1]-x[0]);f=mul(m,x[2]-x[0]);}
#elif TI_TRANSLATION_ONLY_GEOMETRY && defined(TI_PATH_SURFACE)
    float3 e=x[1]-x[0],f=x[2]-x[0];
#elif TI_ORDERED_MATH
    float3 e=ti_rg_mul(m,x[1]-x[0]),f=ti_rg_mul(m,x[2]-x[0]);
#else
    float3 e=mul(m,x[1]-x[0]),f=mul(m,x[2]-x[0]);
#endif
#ifdef TI_PATH_SURFACE
#if TI_RESOLVE_AT_MATERIAL || TI_DEFER_HIT_PLANE
    // Reuse these three positions, including the current pose, for both
    // the anchored hit and the departure plane used by self-hit rejection.
#if TI_ORDERED_MATH
    if(rebuild)ti_resolve_edges(hit,-view,true,ti_rg_mul(m,x[0])+t,e,f);
#elif TI_TRANSLATION_ONLY_GEOMETRY
    if(rebuild)ti_resolve_edges(hit,-view,true,x[0]+t,e,f);
#else
    float3x4 world=float3x4(float4(m[0],t.x),float4(m[1],t.y),float4(m[2],t.z));
    if(rebuild)ti_resolve_edges(hit,-view,true,mul(world,float4(x[0],1)),e,f);
#endif
#endif
    float3 g=hit.normal;
#if TI_DEFER_HIT_PLANE
    // Advance both differentials once, before choosing the mip and
    // propagating the same footprint through a later specular interface.
    if(rebuild){
        footprint.dx=ti_on_plane(footprint.dx+hit.t*footprint.vx,-view,g);
        footprint.dy=ti_on_plane(footprint.dy+hit.t*footprint.vy,-view,g);
    }
#endif
    float3 axis_x=safe_unit(cross(g,view),normalize(cross(abs(view.z)<0.9?float3(0,0,1):float3(0,1,0),view)));
    float3 axis_y=cross(view,axis_x);
#endif
#if TI_TRANSLATION_ONLY_GEOMETRY && defined(TI_PATH_SURFACE)
    const float orientation=1;
    float3 raw_n=n;
#else
    float orientation=determinant(m)<0?-1:1;
    float3x3 cofactor=float3x3(cross(m[1],m[2]),cross(m[2],m[0]),cross(m[0],m[1]));
#if TI_ORDERED_MATH
    float3 raw_n=ti_rg_mul(cofactor,n)*orientation;
#else
    float3 raw_n=mul(cofactor,n)*orientation;
#endif
#endif
    n=safe_unit(raw_n,g);
    float3 plane=cross(e,f);
#if HY_REAR_TRANSMISSION && TI_POINT_COLOR
    footprint.receiverUv=0;
    if(any(footprint.receiverRay!=0) && dot(footprint.receiverRay,g)<-1e-5f){
        float3 offset=footprint.receiverOriginDelta+hit.t*(footprint.receiverRay+view);
        float3 delta=ti_on_plane(offset,footprint.receiverRay,g);
        float2 b=id.zw+float2(dot(cross(delta,f),plane),dot(cross(e,delta),plane))/max(dot(plane,plane),1e-30f);
        // Use a material guide only where the central ray projects onto the
        // sampled triangle. Keep adjacent faces and their visibility intact.
        if(all(b>=0) && b.x+b.y<=1){
            float2 center=uv[0].xy+b.x*(uv[1].xy-uv[0].xy)+b.y*(uv[2].xy-uv[0].xy);
            footprint.receiverUv=float4(result[3].xy,center);
        }
    }
#endif
#ifdef TI_PATH_SURFACE
#if TI_SOLID_LAUNCH_BOUND
    hit.launch_interior=ti_solid_launch_interior(hit.position,w,e,f,plane);
#endif
#if TI_SURFACE_OFFSET
    // Project transform and world-space roundoff onto the geometric
    // normal. A large tangential coordinate alone need not move the ray.
    float3 bounds=max(abs(x[0]),max(abs(x[1]),abs(x[2])));
    // Triangle intersection is evaluated in ray space. Tangential edges
    // can therefore contribute even when the face is exactly at z = 0.
    float3 sides=max(abs(x[1]-x[0]),abs(x[2]-x[0]));
    float extent=max(sides.x,max(sides.y,sides.z));
    float3 scale=max(abs(hit.position),mul(abs(m),max(bounds,extent)));
    hit.normal_offset=4.76837158203125e-7f*dot(abs(g),scale);
#endif
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
    hit.longest_edge_sq=max(dot(e-f,e-f),max(dot(e,e),dot(f,f)));
#endif
#if TI_DISTANT_PATH && TI_ORDERED_MATH
    // This is the early plane rejection test only. ti_split_edge
    // recomputes both face orientations from their local vertices.
    departure=cross(mul(m,x[1]-x[0]),mul(m,x[2]-x[0]));
#else
    departure=plane;
#endif
#endif
    float facing=dot(plane,g)<0?-1:1;
    float flip=dot(n,g)<0?-1:1;
    n*=flip;
    result[0]=float4(n,facing);
    float2 du=uv[1].xy-uv[0].xy,dv=uv[2].xy-uv[0].xy;
    float signUV=du.x*dv.y-du.y*dv.x<0?-1:1;
    float3 axis=abs(n.y)<0.95?float3(0,1,0):float3(1,0,0);
#if TI_UNIFORM_POSE_STRIDE && (TI_HIT_QUEUE || TI_PREPARE_GUIDES)
    // Basic vertices have no tangent. Constant V gives a zero numerator
    // and uses the same orthogonal fallback as any degenerate tangent.
    float3 ts=0;
    const bool generated=true;
    [branch]if(du.y!=0 || dv.y!=0)ts=(e*dv.y-f*du.y)*signUV;
#else
    float3 ts=mul(m,tangent.xyz);
    bool generated=dot(ts,ts)<1e-16f || tangent.w==0;
    if(generated)ts=(e*dv.y-f*du.y)*signUV;
#endif
    ts=safe_unit(ts-n*dot(n,ts),normalize(cross(axis,n)));
    result[1]=float4(ts,generated?signUV*facing:sign(tangent.w)*orientation*flip);
    [unroll] for(uint j=0;j<2;j++){
#ifdef TI_PATH_SURFACE
        // Intersect two orthogonal ray offsets with the tangent plane.
        // Solve in the triangle basis, preserving elongated footprints.
        float3 offset=(j==0?axis_x:axis_y)*diameter;
        float3 projected=j==0?footprint.dx:footprint.dy;
        if(!any(projected!=0)||!all(isfinite(projected)))projected=ti_on_plane(offset,view,g);
        float2 b=float2(dot(cross(projected,f),plane),dot(cross(e,projected),plane))/max(dot(plane,plane),1e-30f);
        if(!all(isfinite(b)))b=0;
        float3 diff=(vertex_n[1]-vertex_n[0])*b.x+(vertex_n[2]-vertex_n[0])*b.y;
#if TI_TRANSLATION_ONLY_GEOMETRY
        diff*=flip;
#else
        diff=mul(cofactor,diff)*(orientation*flip);
#endif
        dn[j]=(diff-n*dot(diff,n))/max(1e-12f,length(raw_n));
#else
        float2 b=weights_at(float2(p)+0.5+(j?float2(0,1):float2(1,0)),t,mul(m,x[0]),e,f,id.zw)-id.zw;
#endif
        result[5+2*j]=(uv[1]-uv[0])*b.x+(uv[2]-uv[0])*b.y;
        result[6+2*j]=(other[1]-other[0])*b.x+(other[2]-other[0])*b.y;
    }
}
