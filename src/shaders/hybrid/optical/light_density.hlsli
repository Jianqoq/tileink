// H55. World-space irradiance from traced finite mesh emitters [Jensen 1996].
// Bucket slots hold independent lists of all receiver hits. Check the
// cell and surface before accumulating to reject hash collisions.
#define OPTICAL_LIGHT_ROW asuint(settings.gates.w)
#define OPTICAL_LIGHT_TARGET asfloat(TI_RAW(OPTICAL_LIGHT_ROW))
#define OPTICAL_MESH_END TI_RAW(OPTICAL_LIGHT_ROW+1u).x
#define OPTICAL_LIGHT_HEADER (OPTICAL_LIGHT_BUCKETS*OPTICAL_LIGHT_SLOTS)
#define OPTICAL_LIGHT_DEPTH 4u
// A reverse light path may use one last reflection at the camera's depth cap.
#define OPTICAL_TERMINAL_REFLECTION (1u<<16u)

float optical_light_pitch(){
    return OPTICAL_LIGHT_TARGET.w/16;
}
float3 optical_light_cell(float3 position){
    return (position-OPTICAL_LIGHT_TARGET.xyz)/optical_light_pitch();
}
uint optical_light_bucket(int3 key,uint object){
    uint3 cell=asuint(key);
    return mix_h(mix_h(cell.x)^mix_h(cell.y+0x85ebca6bu)^mix_h(cell.z+0xc2b2ae35u)^mix_h(object))
        &(OPTICAL_LIGHT_BUCKETS-1u);
}
uint optical_light_record(uint id){
    return 4u*OPTICAL_LIGHT_HEADER+48u*id;
}

#if STAGE_clear_optical_light
void clear_optical_light(uint2 p){
    optical_light_grid.Store(4u*(p.x+p.y*OPTICAL_LIGHT_WIDTH),0u);
}
#endif

#if OPTICAL_LIGHT_DENSITY
float3 optical_light_density(float3 position,float3 normal,uint object,uint layers,uint depth){
    float3 grid=optical_light_cell(position);
    int3 lo=int3(floor(grid-.5));
    float radius=.5*optical_light_pitch();
    float inverse_area=rcp(radius*radius);
    float3 sum=0;
    [loop]for(uint corner=0u;corner<8u;++corner){
        int3 offset=int3(corner&1u,(corner>>1u)&1u,(corner>>2u)&1u);
        uint bucket=optical_light_bucket(lo+offset,object);
        [loop]for(uint slot=0u;slot<OPTICAL_LIGHT_SLOTS;++slot){
            uint head=optical_light_grid.Load(4u*(bucket*OPTICAL_LIGHT_SLOTS+slot));
            [loop]while(head!=0u){
                uint at=optical_light_record(head-1u);
                head=optical_light_grid.Load(at+44u);
                uint4 receiver=optical_light_grid.Load4(at);
                if(receiver.w!=object||any(int3(floor(optical_light_cell(asfloat(receiver.xyz))))!=lo+offset))continue;
                float3 delta=asfloat(receiver.xyz)-position;
                float dist2=dot(delta,delta)*inverse_area;
                if(dist2>=1)continue;
                uint4 plane=optical_light_grid.Load4(at+16u);
                uint steps=plane.w&255u;
                if(steps>depth||((plane.w>>8u)&255u)>layers)continue;
                if(steps==depth&&(plane.w&OPTICAL_TERMINAL_REFLECTION)==0u)continue;
                float3 n=asfloat(plane.xyz);
                if(dot(normal,n)<=.75||abs(dot(normal+n,delta))>.25*radius)continue;
                float3 flux=asfloat(optical_light_grid.Load3(at+32u));
                sum+=flux*(1-dist2);
            }
        }
    }
    // The compact radial kernel integrates to one over receiver area.
    // Convert its irradiance estimate to Lambertian radiance before albedo.
    return sum*(2*inverse_area/(PI_H*PI_H*float(OPTICAL_LIGHT_COUNT)));
}
#endif
