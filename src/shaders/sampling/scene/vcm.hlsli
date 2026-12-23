// Finite-emitter surface vertex connection and merging. One uniformly
// selected light depth per lane bounds storage independently of depth.
// For a path with d internal edges reserve a fraction per eligible split.
// The camera estimator keeps the complement on BOTH sides of its MIS.
// This is a fixed partition of unity, not a density-ratio MIS recursion.
#if TI_VCM
static const float ti_vc_share=0.06f,ti_vm_share=0.18f;
bool ti_connectable(TiLobes l,TiMedia media){
    // No delta or medium transition on either endpoint of a connection.
    return media.depth==0u && l.glass==0 && l.back==0 && l.alpha.x>0.015f &&
           l.alpha.y>0.015f && (l.coat==0 || l.coat_alpha>0);
}
float ti_camera_share(float reserved,uint edges){
    return 1-reserved/max(1u,edges);
}
int3 ti_bucket(float3 x){
    return int3(floor(x/(2*asfloat(TI_RAW(17).w))));
}
uint ti_head(int3 cell){
    uint3 c=asuint(cell);
    return 16u*(ti_pcg(ti_pcg(ti_pcg(c.x)^c.y)^c.z)%(settings.region.x*settings.region.y));
}
uint ti_record_addr(uint id){return 16*settings.region.x*settings.region.y+64*id;}
#if TI_EMIT
void ti_deposit(uint id,TiHit h,float3 toward_light,float3 flux,uint depth){
    uint addr=ti_record_addr(id),prev;
    photon_grid.InterlockedExchange(ti_head(ti_bucket(h.position)),id+1,prev);
    photon_grid.Store4(addr,uint4(asuint(flux),depth));
    photon_grid.Store4(addr+16,uint4(asuint(toward_light),prev));
    photon_grid.Store4(addr+32,uint4(asuint(h.normal),h.obj));
    photon_grid.Store4(addr+48,uint4(asuint(h.uv),h.prim,0u));
}
#else
float4 ti_deposited(uint id){
    uint w=settings.region.x;
    return TI_LOAD(photons,uint2(id%w,id/w));
}
float3 ti_connect_vertex(TiHit h,TiLobes l,float4 m[16],float3 view,uint bounce,uint id,out float3 diffuse){
    diffuse=0;
    float4 point_ws=ti_deposited(id);
    if(point_ws.w<=0)return 0;
    uint addr=ti_record_addr(id);
    uint4 flux=photon_grid.Load4(addr);
    uint edges=bounce+flux.w+1;
    if(edges>settings.features.y)return 0;
    float3 delta=point_ws.xyz-h.position;
    float r2=dot(delta,delta);
    if(r2<=1e-12f || dot(delta,h.normal)<=0)return 0;
    uint4 n=photon_grid.Load4(addr+32);
    if(dot(asfloat(n.xyz),delta)>=0)return 0;
    uint4 attr=photon_grid.Load4(addr+48);
    TiHit y=(TiHit)0;
    y.position=point_ws.xyz;y.normal=asfloat(n.xyz);y.uv=asfloat(attr.xy);y.obj=n.w;y.prim=attr.z;
    float3 v=asfloat(photon_grid.Load3(addr+16));
    float4 material[16],uv;
    float3 dn[2];
    if(!ti_path_material(y,v,0,(TiFootprint)0,dn,material,uv))return 0;
    TiMedia air=ti_media(asfloat(TI_RAW(1).x));
    TiInterface boundary=ti_surface_boundary(air,y.obj,material[14].z>0,max(1.0f,material[3].z),material[8].w>0,material[1].w);
    TiLobes other=ti_material_lobes(material,y.normal,v,boundary);
    float visible=ti_transmittance(h.position,delta,0,1,uint2(h.obj,h.prim),uint2(y.obj,y.prim),255u);
    if(visible==0)return 0;
    float3 d=delta*rsqrt(r2),unused;
    float3 incident=asfloat(flux.xyz)*ti_response(material,other,y.normal,v,-d,false,unused)
                   *(visible*ti_vc_share/(r2*edges));
    float3 value=incident*ti_response(m,l,h.normal,view,d,false,diffuse);
    diffuse*=incident;
    return value;
}
float3 ti_vertex_estimate(TiHit h,TiLobes l,float4 m[16],float3 view,uint2 p,
                         uint bounce,uint index,out float3 diffuse){
    uint count=settings.region.x*settings.region.y;
    uint k=(p.y*settings.region.x+p.x+ti_pcg(index)%count)%count;
    float3 sum=ti_connect_vertex(h,l,m,view,bounce,k,diffuse);
    // A diameter-sized grid needs at most two cells on each axis.
    // The linked lists retain every deposit. Check the key as well as
    // distance to avoid repeated energy from aliased neighbouring cells.
    float radius=asfloat(TI_RAW(17).w);
    int3 lo=ti_bucket(h.position-radius),hi=ti_bucket(h.position+radius);
    [loop]for(uint mask=0;mask<8;mask++){
        int3 cell=lo+int3(mask&1u,(mask>>1u)&1u,mask>>2u);
        if(any(cell>hi))continue;
        uint node=photon_grid.Load(ti_head(cell));
        [loop]while(node!=0){
            uint id=node-1,addr=ti_record_addr(id);
            uint4 incoming=photon_grid.Load4(addr+16);
            node=incoming.w;
            uint4 flux=photon_grid.Load4(addr);
            uint edges=bounce+flux.w;
            if(flux.w==0||edges>settings.features.y)continue;
            uint4 n=photon_grid.Load4(addr+32);
            if(n.w!=h.obj || dot(h.normal,asfloat(n.xyz))<0.97f)continue;
            float3 position=ti_deposited(id).xyz;
            if(any(ti_bucket(position)!=cell))continue;
            float3 offset=(position-h.position)/radius;
            float disk=1-dot(offset,offset);
            float3 d=asfloat(incoming.xyz);
            float cosine=dot(d,h.normal);
            if(disk<=0||abs(dot(offset,h.normal))>0.1f||cosine<=1e-6f)continue;
            // Photon flux is already in area measure. Remove the incident
            // cosine from response and normalize the parabolic disk kernel.
            float3 incident=asfloat(flux.xyz)*(ti_vm_share*2*disk/(3.14159265f*radius*radius*count*edges*cosine));
            float3 matte;
            sum+=incident*ti_response(m,l,h.normal,view,d,false,matte);
            diffuse+=incident*matte;
        }
    }
    return sum;
}
#endif
#endif
