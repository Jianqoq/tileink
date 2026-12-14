// A directional tile uses the full caster depth range. Its orthographic
// width is a fraction of that range, so the depth of one texel is known.
// Compare before interpolating. Reads never cross into adjacent projections.
float shadow_depth(SAMPLE_IMAGE depth,int2 origin,int side,int2 tap) {
    if(any(tap<0)||any(tap>=side))return 2.0f;
    float4 d=READ(depth,origin+tap);
    return d.a>0.0f?unpack_depth(d):2.0f;
}

float directional_visibility(SAMPLE_IMAGE depth,SAMPLE_IMAGE params,LightingParams frame,
                             float3 world,float3 normal,int split) {
    float4x4 matrix=frame.shadow;
    if(HEADER(16).w>0.0f){
        int i=17+4*split;
        matrix=COLUMNS(HEADER(i),HEADER(i+1),HEADER(i+2),HEADER(i+3));
    }
    float3 q=TRANSFORM(matrix,float4(world,1)).xyz;
    if(any(abs(q.xy)>1.0f)||q.z<=0.0f||q.z>=1.0f)return 1.0f;
    float4 options=HEADER(92);
    int side=int(options.x);
    int grid=max(1,int(HEADER(83).x));
    int2 origin=int2(split%grid,split/grid)*side;
    float2 center=(q.xy*float2(0.5f,-0.5f)+0.5f)*options.x-0.5f;
    float density=options.x;
    // A zero directory entry uses the complete parent. Each child includes
    // the entire PCSS footprint, so a filter never samples the next slot.
    float4 directory=HEADER(102);
    if(directory.x>0.0f){
        float2 cells=(q.xy*float2(0.5f,-0.5f)+0.5f)*4.0f;
        int2 cell=min(int2(cells),int2(3,3));
        int page=int(HEADER(103+4*split+cell.y)[cell.x]);
        if(page>0){
            density=directory.x;
            origin=int2(page%grid,page/grid)*side;
            center=(cells-float2(cell))*(density*0.25f)+directory.y-0.5f;
        }
    }
    float dz=HEADER(91)[split]/density;
    float3 l=frame.direction_bias.xyz;
    float3 right=normalize(cross(abs(l.y)>0.99f?float3(1,0,0):float3(0,1,0),l));
    float3 up=cross(l,right);
    float incidence=dot(normal,l);
    // Analytic receiver plane, independent of discontinuous screen derivatives.
    // Clamp at grazing incidence where the projected plane is singular.
    float2 slope=float2(dot(normal,right),-dot(normal,up))*(dz*sign(incidence)/max(0.15f,abs(incidence)));
    float receiver=q.z-dz*(frame.direction_bias.w*256.0f+0.35f*(1.0f-abs(incidence)));
    float radius=0.0f;
    if(options.y>0.0f){
        // Parallel light PCSS. Search a disk around the receiver. The light
        // cone grows by tan(angular radius) per world unit behind a blocker.
        float reach=clamp(q.z*options.y/dz,1.0f,24.0f);
        float blockers=0.0f,separation=0.0f;
        float2 v=float2(1,0);
        for(int k=0;k<16;k++){
            float t=float(k)/15.0f;
            int2 tap=int2(floor(center+0.5f+v*(reach*t*t)));
            float delta=receiver+dot(slope,float2(tap)-center)-shadow_depth(depth,origin,side,tap);
            if(delta>0.0f){separation+=delta;blockers+=1.0f;}
            v=float2(-0.73736888f*v.x-0.67549029f*v.y,0.67549029f*v.x-0.73736888f*v.y);
        }
        radius=min(reach,options.y*separation/(max(blockers,1.0f)*dz));
    }
    // A continuous quadratic B-spline for the contact footprint. For larger
    // penumbrae blend into a low-discrepancy disk of bilinear comparisons.
    float tight=0.0f;
    if(radius<2.0f){
        int2 base=int2(floor(center+0.5f));
        float2 f=center-float2(base);
        float2 a=0.5f*(0.5f-f)*(0.5f-f),b=0.75f-f*f;
        float3 wx=float3(a.x,b.x,1.0f-a.x-b.x),wy=float3(a.y,b.y,1.0f-a.y-b.y);
        for(int y=0;y<3;y++)for(int x=0;x<3;x++){
            int2 p=base+int2(x-1,y-1);
            float z=receiver+dot(slope,float2(p)-center);
            tight+=wx[x]*wy[y]*step(z,shadow_depth(depth,origin,side,p));
        }
        if(radius<=0.75f)return tight;
    }
    float wide=0.0f;
    float2 unit_dir=float2(1,0);
    for(int k=0;k<24;k++){
        float2 tap=center+unit_dir*(radius*sqrt((float(k)+0.5f)/24.0f));
        unit_dir=float2(-0.73736888f*unit_dir.x-0.67549029f*unit_dir.y,0.67549029f*unit_dir.x-0.73736888f*unit_dir.y);
        float2 f=tap-floor(tap);
        for(int y=0;y<2;y++)for(int x=0;x<2;x++){
            int2 p=int2(floor(tap))+int2(x,y);
            float z=receiver+dot(slope,float2(p)-center);
            wide+=(x==0?1.0f-f.x:f.x)*(y==0?1.0f-f.y:f.y)*step(z,shadow_depth(depth,origin,side,p));
        }
    }
    return BLEND(tight,wide/24.0f,smoothstep(0.75f,2.0f,radius));
}

// Compare short rays toward the sun with opaque camera depth. Reject the
// receiver surface, distant silhouettes and samples outside this viewport.
float contact_visibility(SAMPLE_IMAGE depth,SAMPLE_IMAGE params,LightingParams frame,float4x4 projection,
                         float3 world,float3 normal,float reach){
    float3 l=frame.direction_bias.xyz;
    float2 size=float2(frame.extent.xy);
    float4 clip=TRANSFORM(projection,float4(world,1));
    float3 axis_x=HEADER(98).xyz;
    float pixel_width=length(axis_x)*(2.0f*clip.w/size.x);
    if(reach<1.5f*pixel_width||dot(normal,l)<0.02f)return 1.0f;
    // Unproject reciprocal depth without cancellation in the far field.
    float3 axis_y=HEADER(99).xyz,axis_z=HEADER(100).xyz;
    float2 span=HEADER(101).xy;
    float3 start=world+normal*(pixel_width*0.45f);
    float result=1.0f;
    for(int i=1;i<=12;i++){
        float t=float(i)/12.0f;
        float4 h=TRANSFORM(projection,float4(start+l*(reach*t),1));
        if(h.w<=0.0f||h.z<0.0f||h.z>h.w)break;
        float2 st=h.xy/h.w*float2(0.5f,-0.5f)+0.5f;
        if(any(st<0.0f)||any(st>=1.0f))break;
        int2 p=int2(st*size);
        float4 d=READ(depth,p);
        if(d.a==0.0f)continue;
        float2 uv=(float2(p)+0.5f)/size*float2(2,-2)+float2(-1,1);
        float z=camera_depth(d,span);
        float delta=h.w-z;
        float3 pos=frame.eye_exposure.xyz+z*(uv.x*axis_x+uv.y*axis_y+axis_z);
        float uncertainty=depth_error(d,z,span);
        if(delta>uncertainty && delta<max(reach*0.2f,2.0f*pixel_width) && dot(pos-world,normal)>max(uncertainty,pixel_width*0.5f)){
            result=min(result,smoothstep(0.55f,1.0f,t));
        }
    }
    return result;
}
