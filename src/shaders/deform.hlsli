// Input is a permanent, target-major float atlas. Each invocation owns
// three output texels in the stream consumed by *all* graphics passes.
uint index = tid.y*256u + tid.x;
float4 header = POSE(0);
uint count = uint(header.x);
if (index >= count) return;
uint bones = uint(header.y);
uint targets = uint(header.z);
float3 p = BIND(index*5u).xyz;
float3 n = BIND(index*5u+1u).xyz;
float4 t = BIND(index*5u+2u);
for (uint k=0;k<targets;k++) {
    float weight = POSE(1u+k/4u)[k%4u];
    if (weight == 0.0f) continue;
    uint offset = count*5u+(k*count+index)*3u;
    p += BIND(offset).xyz * weight;
    n += BIND(offset+1u).xyz * weight;
    t.xyz += BIND(offset+2u).xyz * weight;
}
if (bones>0u) {
    uint4 ids = uint4(BIND(index*5u+3u));
    float4 weights = BIND(index*5u+4u);
    float3 x=float3(0,0,0),y=x,z=x,o=x;
    for(uint j=0;j<4u;j++) {
        if (weights[j]==0.0f) continue;
        uint a=4u*(uint(header.w)+ids[j]);
        x+=PALETTE(a).xyz*weights[j];
        y+=PALETTE(a+1u).xyz*weights[j];
        z+=PALETTE(a+2u).xyz*weights[j];
        o+=PALETTE(a+3u).xyz*weights[j];
    }
    float total=dot(weights,float4(1,1,1,1));
    if(total>0.0f){
        p=(p.x*x+p.y*y+p.z*z+o)/total;
        float det=dot(x,cross(y,z));
        float sign_det=det<0.0f?-1.0f:1.0f;
        float3 cofactor=n.x*cross(y,z)+n.y*cross(z,x)+n.z*cross(x,y);
        if(dot(cofactor,cofactor)>1e-24f)n=cofactor*sign_det;
        float3 tangent=t.x*x+t.y*y+t.z*z;
        t=float4(tangent*rsqrt(max(dot(tangent,tangent),1e-24f)),t.w*sign_det);
    }
}
uint2 at=uint2(3u*tid.x,tid.y);
STORE(at,float4(p,1));
STORE(at+uint2(1,0),float4(n*rsqrt(max(dot(n,n),1e-24f)),0));
STORE(at+uint2(2,0),t);
