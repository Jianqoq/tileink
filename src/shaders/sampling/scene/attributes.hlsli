float3 safe_unit(float3 v,float3 fallback){
    float d=dot(v,v);
    return d>1e-20f && isfinite(d)?v*rsqrt(d):fallback;
}
// Shared by the primary reconstruction and the resident path queries.
void ti_attributes(float4 id,float3 g,uint2 p,float3 view,float diameter,
#ifdef TI_PATH_SURFACE
                   TiFootprint footprint,out float3 dn[2],
#endif
                   out float4 result[9]){
    [unroll]for(uint k=0;k<9;k++)result[k]=0;
#ifdef TI_PATH_SURFACE
    float3 vertex_n[3];
    float3 axis_x=safe_unit(cross(g,view),normalize(cross(abs(view.z)<0.9?float3(0,0,1):float3(0,1,0),view)));
    float3 axis_y=cross(view,axis_x);
#endif
    uint addr=16+80*uint(id.x);
    float4 info=asfloat(objects.Load4(addr));
    float3x3 m=float3x3(asfloat(objects.Load3(addr+16)),asfloat(objects.Load3(addr+32)),asfloat(objects.Load3(addr+48)));
    float3 t=float3(asfloat(objects.Load(addr+28)),asfloat(objects.Load(addr+44)),asfloat(objects.Load(addr+60)));
    uint slot=uint(info.x)*3;
#ifdef TI_BASIC_VERTEX
    const uint stride=32;
#else
    uint stride=uint(abs(info.w));
#endif
    uint3 tri=mesh_buffers[NonUniformResourceIndex(slot+1)].Load3(12*uint(id.y));
    uint stream=info.w<0?slot+2:slot;
    float3 x[3],n=0;
    float4 tangent=0,uv[3],other[3],color[3];
    float3 w=float3(1-id.z-id.w,id.zw);
    [unroll] for(uint i=0;i<3;i++){
        uint base=stride*tri[i],v=info.w<0?48*tri[i]:base;
        x[i]=asfloat(mesh_buffers[NonUniformResourceIndex(stream)].Load3(v));
        float3 ni=asfloat(mesh_buffers[NonUniformResourceIndex(stream)].Load3(v+(info.w<0?16:12)));
        n+=w[i]*ni;
#ifdef TI_PATH_SURFACE
        vertex_n[i]=ni;
#endif
        uv[i]=float4(asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load2(base+24)),0,0);
        other[i]=0;
#ifndef TI_BASIC_VERTEX
        if(stride>32){
            tangent+=w[i]*asfloat(mesh_buffers[NonUniformResourceIndex(stream)].Load4(v+32));
            color[i]=asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load4(base+48));
            uv[i].zw=asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load2(base+64));
            other[i]=asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load4(base+72));
        }else
#endif
        color[i]=1;
        result[3]+=uv[i]*w[i]; result[4]+=other[i]*w[i];
    }
    // Interpolate differences so constant color and opacity remain exact.
    // A rounded sum of three weights can drop 1 to the preceding half.
    precise float4 rgba=color[0]+id.z*(color[1]-color[0])+id.w*(color[2]-color[0]);
    result[2]=rgba;
    float3 e=mul(m,x[1]-x[0]),f=mul(m,x[2]-x[0]);
    float orientation=determinant(m)<0?-1:1;
    float3x3 cofactor=float3x3(cross(m[1],m[2]),cross(m[2],m[0]),cross(m[0],m[1]));
    float3 raw_n=mul(cofactor,n)*orientation;
    n=safe_unit(raw_n,g);
    float facing=dot(cross(e,f),g)<0?-1:1;
    float flip=dot(n,g)<0?-1:1;
    n*=flip;
    result[0]=float4(n,facing);
    float2 du=uv[1].xy-uv[0].xy,dv=uv[2].xy-uv[0].xy;
    float signUV=du.x*dv.y-du.y*dv.x<0?-1:1;
    float3 axis=abs(n.y)<0.95?float3(0,1,0):float3(1,0,0);
    float3 ts=mul(m,tangent.xyz);
    bool generated=dot(ts,ts)<1e-16f || tangent.w==0;
    if(generated)ts=(e*dv.y-f*du.y)*signUV;
    ts=safe_unit(ts-n*dot(n,ts),normalize(cross(axis,n)));
    result[1]=float4(ts,generated?signUV*facing:sign(tangent.w)*orientation*flip);
    [unroll] for(uint j=0;j<2;j++){
#ifdef TI_PATH_SURFACE
        // Intersect two orthogonal ray offsets with the tangent plane.
        // Solve in the triangle basis, preserving elongated footprints.
        float3 offset=(j==0?axis_x:axis_y)*diameter;
        float3 projected=j==0?footprint.dx:footprint.dy;
        if(!any(projected!=0)||!all(isfinite(projected)))projected=ti_on_plane(offset,view,g);
        float3 plane=cross(e,f);
        float2 b=float2(dot(cross(projected,f),plane),dot(cross(e,projected),plane))/max(dot(plane,plane),1e-30f);
        if(!all(isfinite(b)))b=0;
        float3 diff=(vertex_n[1]-vertex_n[0])*b.x+(vertex_n[2]-vertex_n[0])*b.y;
        diff=mul(cofactor,diff)*(orientation*flip);
        dn[j]=(diff-n*dot(diff,n))/max(1e-12f,length(raw_n));
#else
        float2 b=weights_at(float2(p)+0.5+(j?float2(0,1):float2(1,0)),t,mul(m,x[0]),e,f,id.zw)-id.zw;
#endif
        result[5+2*j]=(uv[1]-uv[0])*b.x+(uv[2]-uv[0])*b.y;
        result[6+2*j]=(other[1]-other[0])*b.x+(other[2]-other[0])*b.y;
    }
}
