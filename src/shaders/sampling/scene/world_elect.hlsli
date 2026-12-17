if(any(p>=settings.region.xy))return;
TI_STORE(p,float4(0,0,0,0));
if(settings.region.z==0)return;
uint2 row=uint2(0,settings.region.y);
float4 v=TI_LOAD(guide_in,p);
float4 pos=TI_LOAD(guide_hits,p+3*row);
if(v.w<=0||pos.w<=0||dot(v.xyz,TI_LOAD(guide_hits,p).xyz)<=0)return;
uint n=settings.region.x*((settings.region.y+1u)/2u);
uint pixels=settings.region.x*settings.region.y;
uint id=p.x+p.y*settings.region.x;
uint obj=uint(TI_LOAD(guide_hits,p+row).x);
uint2 neighbor=min(p+uint2(1,1),settings.region.xy-1u);
bool fine=TI_LOAD(guide_hits,neighbor+row).x!=float(obj) ||
    ti_refine(dot(TI_LOAD(guide_hits,p).xyz,TI_LOAD(guide_hits,neighbor).xyz),
              v.w,TI_LOAD(guide_in,neighbor).w);
if(uint(fine)!=settings.options.x)return;
uint k=ti_world_base(ti_world_tag(pos.xyz,obj,fine),n)+ti_world_bin(v.xyz)%min(4u,n);
// A different deterministic rotation per frame. Read data only after
// the whole election completes, never race a payload against a winner.
guide_slots.InterlockedMax(16*k,1+(id+ti_pcg(settings.region.w)%pixels)%pixels);
}
