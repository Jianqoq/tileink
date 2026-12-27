// An independent stream. Never write to the live color or to an RR input.
// Alpha stores the second central moment of scene-linear luminance. A
// negative moment permanently invalidates a pixel until the film is reset.
float luma(float3 rgb){return dot(rgb,float3(0.2126,0.7152,0.0722));}
#ifdef REDUCE_ERROR
Texture2D<float4> film:register(t0);
RWTexture2D<float4> blocks:register(u1);
groupshared float4 pending[256];

[numthreads(16,16,1)]
void main(uint2 p:SV_DispatchThreadID,uint2 block:SV_GroupID,uint lane:SV_GroupIndex){
    uint w,h;film.GetDimensions(w,h);
    float4 contribution=0;
    if(p.x<w && p.y<h){
        float4 v=film[p];
        float y=luma(v.rgb);
        contribution=float4(max(v.a,0),y*y,v.a<0 ? 1.0 : 0.0,1.0);
    }
    pending[lane]=contribution;
    GroupMemoryBarrierWithGroupSync();
    for(uint n=128;n!=0;n>>=1){
        if(lane<n)pending[lane]+=pending[lane+n];
        GroupMemoryBarrierWithGroupSync();
    }
    if(lane==0)blocks[block]=pending[0];
}
#else
cbuffer Count:register(b0){uint count;uint3 pad;};
Texture2D<float4> previousFilm:register(t1);
Texture2D<float4> path:register(t2);
RWTexture2D<float4> updated:register(u3);

[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID){
    uint w,h;path.GetDimensions(w,h);
    if(p.x>=w || p.y>=h)return;
    float4 v=path[p];
    float4 prev=count==1 ? 0 : previousFilm[p];
    float3 delta=v.rgb-prev.rgb;
    float3 mean=prev.rgb+delta/float(count);
    float m2=prev.a+max(0,luma(delta)*luma(v.rgb-mean));
    bool ok=prev.a>=0 && v.a>=1 && all(isfinite(mean)) && isfinite(m2);
    updated[p]=ok ? float4(mean,m2) : float4(0,0,0,-1);
}
#endif
