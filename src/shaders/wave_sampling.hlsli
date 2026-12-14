// Sample each periodic field in world metres. The Jacobian and slopes
// share the exact displacement phase used for the camera intersection.
float4 wave_band(IMAGE field,float2 at_xz,int band){
    float scale=band==0?1.0f:(band==1?8.0f:64.0f);
    float2 st=at_xz*scale;
    int2 lo=int2(floor(st));
    float2 f=st-floor(st);
    int l=lo.x&255,r=(lo.x+1)&255,t=(lo.y&255)+band*256,b=((lo.y+1)&255)+band*256;
    return MIX(MIX(FETCH(field,int2(l,t)),FETCH(field,int2(r,t)),f.x),
               MIX(FETCH(field,int2(l,b)),FETCH(field,int2(r,b)),f.x),f.y);
}
float4 wave_at(IMAGE field,float2 xz,float footprint){
    float4 reference=float4(0,0,0,1);
    float4 w=MIX(wave_band(field,xz,0),reference,smoothstep(0.96f,6.0f,footprint));
    float medium=1.0f-smoothstep(0.12f,0.75f,footprint);
    float fine=1.0f-smoothstep(0.015f,0.094f,footprint);
    if(medium>0.0f)w+=(wave_band(field,xz,1)-reference)*medium;
    if(fine>0.0f)w+=(wave_band(field,xz,2)-reference)*fine;
    return w;
}
