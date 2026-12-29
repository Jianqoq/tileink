// A small bright emitter can produce a narrow shadow on a rough surface.
// Partition its *first* connection before denoising. Keep ordinary ReSTIR
// and BSDF sampling everywhere outside the local integration volume.
// See docs/native/research-credits.md D29, D32, D34.
uint hy_local_table() {
    return TI_RAW(2u).w;
}
uint hy_local_count() {
    return TI_RAW(hy_local_table()).x;
}
uint4 hy_local_key(uint i) {
    return TI_RAW(hy_local_table()+2u+2u*i);
}
float hy_local_weight(float3 pos,uint i) {
    float4 sphere=asfloat(TI_RAW(hy_local_table()+1u+2u*i));
    float3 delta=pos-sphere.xyz;
    return saturate(2-2*dot(delta,delta)*sphere.w);
}
bool hy_local_receiver(HySurface m) {
    return hy_joint_filtered(m) && hy_joint(m) && m.rough*m.rough>=0.08f;
}
// The same factor must apply to explicit diffuse connections, shared
// reflection hits and their optical replays. Do not remove any secondary GI.
float hy_residual(uint object,float3 pos) {
    uint count=hy_local_count();
    [loop]for(uint i=0u;i<count;++i) {
        if(hy_local_key(i).x==object)return 1-hy_local_weight(pos,i);
    }
    return 1;
}
float3 hy_local_scale(HySurface m) {
    return max(1e-3f,hy_diffuse(m)+m.f0);
}
