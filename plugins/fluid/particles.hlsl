// Particle coordinates are in cell units, velocity in metres/second.
// The wet-column index is one-based. A zero entry denotes a solid bank.
int2 column(int2 i) { return int2(cells[int2(i.x,i.y%pitch)].xy); }
int layer(int2 i) { return i.y/pitch; }
bool live(int2 i) {
    int2 c=column(i);
    return c.y>0 && water[c].x > (layer(i)+.01)*dx;
}
int2 at(int2 c, int k) {
    if(k<0 || k>=levels || any(c<0) || any(c>=dims)) return -1;
    int idx=int(lookup[c].x)-1;
    return idx<0 ? int2(-1,-1) : int2(idx%stride,idx/stride+k*pitch);
}
float3 current(int2 c) {
    float3 q=water[c].xyz;
    return float3(q.yz/max(q.x,.001),0);
}
float elevation(int2 c) { return (bed[c].x+water[c].x)/dx; }
float3 center(int2 i) {
    int2 c=column(i);
    float depth=water[c].x/dx;
    return float3(float2(c)+.5, elevation(c)-layer(i)-.5*saturate(depth-layer(i)));
}
float3 particle(float4 p,int2 i) { return p.w>0 ? p.xyz : center(i); }
float3 velocityAt(float4 v,int2 i) { return v.w>0 ? v.xyz : current(column(i)); }
float3 confine(float3 p,int2 i) {
    // One moving marker per occupied stratum. Refresh a marker upon
    // leaving the stencil to maintain bounded neighbor lists.
    float3 a=center(i);
    if(any(abs(p-a)>.49)) return a;
    p.z=max(p.z,bed[column(i)].x/dx+.001);
    return p;
}
