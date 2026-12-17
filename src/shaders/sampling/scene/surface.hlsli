float3 safe_unit(float3 v,float3 fallback){
    float d=dot(v,v);
    return d>1e-20f && isfinite(d)?v*rsqrt(d):fallback;
}
// Intersect neighboring pixel rays with this triangle's plane by solving
// homogeneous barycentrics. Works even for an infinite far plane.
float2 weights_at(float2 pixel,float3 origin,float3 a,float3 e,float3 f,float2 fallback){
    float2 q=(pixel/settings.region.xy-0.5f)*float2(2,-2);
    float4 h=float4(q,0,1);
    float4 r0=asfloat(TI_RAW(0)),r1=asfloat(TI_RAW(1)),r2=asfloat(TI_RAW(2)),r3=asfloat(TI_RAW(3));
    // Subtract the instance origin in homogeneous space before evaluating
    // pixel offsets. Both very distant neighbors can round to the same world X.
    r0-=origin.x*r3; r1-=origin.y*r3; r2-=origin.z*r3;
    float4 v=float4(dot(r0,h),dot(r1,h),dot(r2,h),dot(r3,h));
    float3 t=v.xyz-a*v.w;
    float3 d=float3(r0.z,r1.z,r2.z)-a*r3.z;
    // Cramer numerators contain the homogeneous weight as well. Divide it
    // out before differencing. An infinite far plane may have v.w == 0.
    float3 plane=cross(e,f);
    float det=dot(plane,d)*v.w-dot(plane,t)*r3.z;
    if(det==0) return fallback;
    float2 uv=float2(dot(cross(t,f),d),dot(cross(e,t),d))/det;
    return all(isfinite(uv))?uv:fallback;
}
void surface(uint2 p){
    uint2 size=settings.region.xy;
    float4 result[9];
    [unroll] for(uint k=0;k<9;k++)result[k]=0;
    if(visibility.Load(int3(p+uint2(0,3*size.y),0)).w>0){
        float4 id=visibility.Load(int3(p+uint2(0,size.y),0));
        float3 g=visibility.Load(int3(p,0)).xyz;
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
            n+=w[i]*asfloat(mesh_buffers[NonUniformResourceIndex(stream)].Load3(v+(info.w<0?16:12)));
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
        n=safe_unit(mul(cofactor,n)*orientation,g);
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
            float2 b=weights_at(float2(p)+0.5+(j?float2(0,1):float2(1,0)),t,mul(m,x[0]),e,f,id.zw)-id.zw;
            result[5+2*j]=(uv[1]-uv[0])*b.x+(uv[2]-uv[0])*b.y;
            result[6+2*j]=(other[1]-other[0])*b.x+(other[2]-other[0])*b.y;
        }
    }
#ifdef PACKED
    dst[p]=asfloat(uint4(pack_unit(result[0]),pack_unit(result[1]),pack_pairs(result[2])));
    [unroll] for(uint k=1;k<4;k++)dst[p+uint2(k%2,k/2)*size]=asfloat(uint4(pack_pairs(result[1+2*k]),pack_pairs(result[2+2*k])));
#else
    [unroll] for(uint k=0;k<9;k++)dst[p+uint2(k%3,k/3)*size]=result[k];
#endif
}
