
// A pool draw retains its inverse light probability and two independent
// shape coordinates. Selection never depends on a previous frame.
void build_pool(uint2 p){
    uint id=p.y*256u+p.x;
    uint seed=mix_h(id^mix_h(FRAME_NO+settings.options.x));
    float inv;
    uint key=ti_static_draw(light_distribution,LAMPS.x,uniform_h(seed),inv,LAMPS.y);
    dst[p]=float4(float(key),uniform_h(seed+1u),uniform_h(seed+2u),inv);
}
