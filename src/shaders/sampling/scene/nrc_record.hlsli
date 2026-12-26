// Shared by the path shader and the separately built RTXGI adapter.
// Keep the same writer for partial tiles at the right and bottom edges.
uint2 ti_nrc_seed(uint2 cell,uint2 extent,uint frame){
    uint h=(cell.x*747796405u+cell.y*2891336453u+frame*277803737u);
    h=(h^(h>>16))*2246822519u;
    uint2 corner=8u*cell;
    return corner+uint2(h&65535u,h>>16u)%min(8u,extent-corner);
}
// Integer codes up to 24 bits survive an RGBA32F texture round trip.
float ti_nrc_rgb(float3 c){
    uint3 v=uint3(round(saturate(c)*255));
    return float(v.x|(v.y<<8)|(v.z<<16));
}
float3 ti_nrc_unpack_rgb(float c){
    return float3((uint(c)>>uint3(0,8,16))&255u)/255.f;
}
float ti_nrc_dir(float3 n){
    float2 v=n.xy/max(1e-12f,dot(abs(n),float3(1,1,1)));
    if(n.z<0)v=(1-abs(v.yx))*float2(v.x<0?-1:1,v.y<0?-1:1);
    uint2 q=uint2(round(saturate(v*.5f+.5f)*4095));
    return float(q.x|(q.y<<12));
}
float3 ti_nrc_unpack_dir(float d){
    float2 v=float2(uint(d)&4095u,uint(d)>>12)*(2.f/4095)-1;
    float3 n=float3(v,1-abs(v.x)-abs(v.y));
    if(n.z<0)n.xy=(1-abs(v.yx))*float2(v.x<0?-1:1,v.y<0?-1:1);
    return normalize(n);
}
