float heightAt(float2 grid) {
    int2 c=clamp(int2(floor(grid)),0,dims-2);
    float2 a=saturate(grid-c);
    float4 row=lerp(surface[c],surface[c+int2(1,0)],a.x);
    float4 above=lerp(surface[c+int2(0,1)],surface[c+1],a.x);
    float4 value=lerp(row,above,a.y);
    return value.x/max(value.w,.0001);
}
[numthreads(8,8,1)]
void deform(uint2 id:SV_DispatchThreadID) {
    uint w,h;
    base.GetDimensions(w,h);
    if (id.y>=h) return;
    uint2 uv=uint2(id.x*2,id.y);
    float3 p=base[uv].xyz;
    float3 n=base[uv+uint2(1,0)].xyz;
    if (abs(n.z)<1e-6) n=float3(0,0,1);
    float2 grid=(p.xy-origin)/dx-.5;
    float2 x=float2(.5,0), y=x.yx;
    float2 gradient=float2(heightAt(grid+x)-heightAt(grid-x),heightAt(grid+y)-heightAt(grid-y))/dx;
    int2 c=clamp(int2(floor(grid)),0,dims-2);
    float2 f=saturate(grid-c);
    float4 state=lerp(lerp(water[c],water[c+int2(1,0)],f.x),
                      lerp(water[c+int2(0,1)],water[c+1],f.x),f.y);
    // Wave dispersion advances the crests. Avoid an unbounded flow*time
    // coordinate distortion across long simulations.
    float t=clockData.x;
    float2 a=p.xy;
    float2 dir=float2(.28,.96);
    float2 crossDir=float2(.8,-.6);
    float2 phase=float2(dot(a,dir)*6.1,dot(a,crossDir)*10.3)-t*sqrt(g*float2(6.1,10.3));
    float envelope=saturate(state.x*4)*(.004+.009*state.w);
    float2 slope=cos(phase)*float2(6.1,4.12);
    gradient+=envelope*(slope.x*dir+slope.y*crossDir);
    float lift=0;
    if(state.w>.001) {
        uint width,rows;
        film.GetDimensions(width,rows);
        int2 size=int2(width,rows/3);
        float2 st=float2(base[uv].w,base[uv+uint2(1,0)].w);
        int2 j=clamp(int2(st*size),1,size-2);
        int2 tap=j+int2(0,size.y);
        int2 u=int2(1,0), v=u.yx;
        // The data layer's alpha is aerated thickness, not a cutout mask.
        // Resolve a footprint of several texels to avoid spiky silhouettes.
        float l=film[tap-u].a, r=film[tap+u].a, b=film[tap-v].a, h1=film[tap+v].a;
        lift=.04*(.5*film[tap].a+.125*(l+r+b+h1));
        float2 scale=dx*float2(coordinateMap[int2(j.x+1,0)].x-coordinateMap[int2(j.x-1,0)].x,
                              coordinateMap[int2(j.y+1,0)].y-coordinateMap[int2(j.y-1,0)].y);
        gradient+=.04*float2(r-l,h1-b)/max(.065,scale);
    }
    p.z+=heightAt(grid)+envelope*dot(sin(phase),float2(1,.4))+lift;
    dst[uv]=float4(p,1);
    dst[uv+uint2(1,0)]=float4(normalize(float3(n.xy-gradient*n.z,n.z)),0);
}
