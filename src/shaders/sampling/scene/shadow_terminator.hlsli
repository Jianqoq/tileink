// H22, H28. Estimate the convex smooth receiver from the posed vertex
// tangent planes. The barycentric point is relative to vertex A so that
// camera or instance translation cannot change the local displacement.
float3 ti_smooth_shadow_lift(uint2 face,float2 bary,float3 geometric,float3 direction){
    float3 a,b,c;
    uint3 ids;
    float3x3 world=(float3x3)ti_indexed_triangle(face.x,face.y,a,b,c,ids);
    float3x3 cofactor=float3x3(cross(world[1],world[2]),cross(world[2],world[0]),cross(world[0],world[1]));
    float4 layout=ti_table(objects,1u+5u*face.x);
    bool posed=layout.w<0;
    uint stream=uint(layout.x)*3u+(posed?2u:0u);
    uint stride=posed?(layout.w<-255?48u:32u):uint(layout.w);
    float3 e=mul(world,b-a), f=mul(world,c-a);
    float3 corners[3]={float3(0,0,0),e,f};
    float3 weights=float3(1-bary.x-bary.y,bary);
    float3 position=bary.x*e+bary.y*f;
    float3 lift=0, smooth_normal=0;
    [unroll]for(uint i=0;i<3u;++i){
        float3 vertex_normal=asfloat(TI_MESH(stream).Load3(stride*ids[i]+(posed?16u:12u)));
        float3 n=mul(cofactor,vertex_normal);
        float length2=dot(n,n);
        if(!(length2>0 && isfinite(length2)))return 0;
        n*=rsqrt(length2);
        if(dot(n,geometric)<0)n=-n;
        smooth_normal+=weights[i]*n;
        lift+=weights[i]*dot(corners[i]-position,n)*n;
    }
    // Constant normals cancel and concave patches displace inward.
    // The tangent extrapolation is twice the sagitta on a short arc.
    float tolerance=4.76837158203125e-7f*max(length(e),length(f));
    if(dot(smooth_normal,direction)<=0 || dot(lift,geometric)<=tolerance)return 0;
    return 0.5f*lift;
}
