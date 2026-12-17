// The compact shadow worklist follows the two-ended path list. No
// visibility readback, duplicate BVH sampling or atomics on radiance.
uint job=((p.y/8u)*4096u+p.x/8u)*64u+lane;
if(job>=worklist.Load(12))return;
uint id=worklist.Load(16u+4u*(settings.region.x*settings.region.y+job));
uint addr=id*TI_RAW(3).w;
uint4 x=path_state.Load4(addr),n=path_state.Load4(addr+16);
TiHit h=(TiHit)0;
h.position=asfloat(x.xyz);h.obj=x.w;
h.normal=asfloat(n.xyz);h.prim=n.w;
uint passes=1u+TI_RAW(5).w;
uint sample_id=settings.options.w/passes|((settings.options.w%passes)<<30u);
uint2 pixel=uint2(id%settings.region.x,id/settings.region.x);
TiConnection c=ti_connect(h,false,true,pixel,settings.features.x,sample_id);
addr+=TI_RAW(3).w-32u;
path_state.Store4(addr,asuint(float4(c.ray.direction,c.ray.distance_to_light)));
TI_STORE(pixel,float4(c.ray.emission,c.ray.cone));
path_state.Store4(addr+16,uint4(asuint(float3(c.weight,c.mass,c.ray.density)),c.id));
}
