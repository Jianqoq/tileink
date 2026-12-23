float3 encode(float3 c) {
    c=saturate(c);
    return min(12.92*c,1.055*pow(max(.0031308,c),1./2.4)-.055);
}
float hash(float2 p) {
    float3 v=frac(p.xyx*float3(.1031,.1030,.0973));
    v+=dot(v,v.yzx+33.33);
    return frac((v.x+v.y)*v.z);
}
float noise2(float2 p) {
    float2 a=floor(p), f=frac(p);
    f=f*f*(3-2*f);
    return lerp(lerp(hash(a),hash(a+float2(1,0)),f.x),
                lerp(hash(a+float2(0,1)),hash(a+1),f.x),f.y);
}
float4 flowAt(float2 grid) {
    int2 c=clamp(int2(floor(grid)),0,dims-2);
    float2 t=saturate(grid-c);
    return lerp(lerp(water[c],water[c+int2(1,0)],t.x),
                lerp(water[c+int2(0,1)],water[c+1],t.x),t.y);
}
float2 velocity(float4 q) { return q.yz/max(.01,q.x); }
// A 3D field keeps metric detail on sloping faces. Interpolate adjacent
// slices rather than pulling a horizontal decal down each cascade.
float noise3(float3 p) {
    float z=floor(p.z);
    float2 st=p.xy+z*float2(17,31);
    return lerp(noise2(st),noise2(st+float2(17,31)),smoothstep(0.,1.,p.z-z));
}
float4 details(float2 grid,float2 v,float height,float phase,float shear) {
    // Midpoint characteristic. Limit the accumulated velocity gradient per
    // window, so adjacent backtraces cannot travel many cells apart.
    float age=phase*min(.46,.52/max(.01,shear));
    float2 mid=grid-.5*age*v/dx;
    float2 drift=(grid+.5)*dx-age*velocity(flowAt(mid));
    float2 distort=float2(noise2(drift*2.7),noise2(drift*3.1+2.9));
    float2 a=drift+.045*distort;
    float3 waves=cos(float3(dot(a,float2(14,31)),dot(a,float2(-39,20)),
                            dot(a,float2(21,-66)))-age*float3(18,21,26));
    float2 slopes=float2(.47,.86)*waves.x+float2(-.61,.37)*waves.y+float2(.25,-.52)*waves.z;
    float3 p=float3(a,height);
    float pocket=noise3(p*5.7);
    float froth=.31*pocket+.30*noise3(p*15)+.24*noise3(p*37)+.15*noise3(p*77);
    return float4(slopes,froth,pocket);
}
[numthreads(8,8,1)]
void optics(uint2 id:SV_DispatchThreadID) {
    if(any(id>=mapSize)) return;
    float2 uv=float2(coordinateMap[int2(id.x,0)].x,coordinateMap[int2(id.y,0)].y);
    int2 c=clamp(int2(floor(uv-.5)),0,dims-2);
    float2 t=saturate(uv-.5-c);
    float4 field=lerp(lerp(surface[c],surface[c+int2(1,0)],t.x),
                      lerp(surface[c+int2(0,1)],surface[c+1],t.x),t.y);
    uint2 dataId=id+uint2(0,mapSize.y), normalId=dataId+uint2(0,mapSize.y);
    if(field.w<.001) {
        dst[id]=float4(encode(tint),1);
        dst[dataId]=float4(clarity,rough,0,0);
        dst[normalId]=float4(.5,.5,1,1);
        return;
    }
    float4 q=lerp(lerp(water[c],water[c+int2(1,0)],t.x),
                  lerp(water[c+int2(0,1)],water[c+1],t.x),t.y);
    float2 v=velocity(q);
    float2 dvx=velocity(water[c+int2(1,0)])-velocity(water[c]);
    float2 dvy=velocity(water[c+int2(0,1)])-velocity(water[c]);
    float shear=sqrt(dot(dvx,dvx)+dot(dvy,dvy))/dx;
    float height=field.x+lerp(lerp(bed[c].y,bed[c+int2(1,0)].y,t.x),
                             lerp(bed[c+int2(0,1)].y,bed[c+1].y,t.x),t.y);
    float t0=frac(clockData.x/.46)-.5, t1=frac(t0+1)-.5;
    float4 d=lerp(details(uv-.5,v,height,t0,shear),details(uv-.5,v,height,t1,shear),
                  smoothstep(0.,.5,abs(t0)));
    float churn=saturate(field.z);
    float foam=smoothstep(.59,.77,d.z+.20*churn)*saturate(3*churn);
    float thickness=churn*smoothstep(.31,.81,d.w)*saturate(.25+foam);
    float2 slope=(.024+.16*churn)*d.xy;
    float3 n=normalize(float3(-slope,1));
    float depth=1-exp(-field.y);
    float3 albedo=lerp(tint*float3(1.6,1.25,.85),tint,depth);
    float tr=lerp(clarity,clarity*.45,depth)*(1-foam);
    dst[id]=float4(encode(lerp(albedo,aerated,foam)),1);
    dst[dataId]=float4(tr,lerp(rough,.47,foam),0,thickness);
    dst[normalId]=float4(n*.5+.5,1);
}
