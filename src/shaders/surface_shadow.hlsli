// A directional tile uses the full caster depth range. Its orthographic
// width is a fraction of that range, so the depth of one texel is known.
// Compare before interpolating. Reads never cross into adjacent projections.
float shadow_depth(SAMPLE_IMAGE depth,int2 origin,int side,int2 tap) {
    if(any(tap<0)||any(tap>=side))return 2.0f;
    float4 d=READ(depth,origin+tap);
    return d.a>0.0f?unpack_depth(d):2.0f;
}

#define SMRT_IMAGE SAMPLE_IMAGE
/* SUN RAYS */
float filter_shadow(SAMPLE_IMAGE depth,LightingParams frame,float receiver_depth,float3 normal,float curvature,
                    int2 origin,int side,float2 center,float dz,float sun,int rays) {
    float3 l=frame.direction_bias.xyz;
    float3 right=normalize(cross(abs(l.y)>0.99f?float3(1,0,0):float3(0,1,0),l));
    float3 up=cross(l,right);
    float incidence=dot(normal,l);
    // Use the actual page scale. Hard faces retain exact plane offsets.
    float2 projected=float2(dot(normal,right),-dot(normal,up));
    float bend=curvature*dz;
    float2 slope=projected*(dz*receiver_gradient(incidence,bend));
    float lift=receiver_lift(bend,incidence);
    center+=lift*projected;
    receiver_depth-=dz*lift*incidence;
    float receiver=receiver_depth-dz*(frame.direction_bias.w*256.0f+0.35f*(1.0f-abs(incidence)));
    float radius=0.0f,visibility=0.0f;
    if(rays>0&&sun>0.0f){
        float2 result=trace_sun(depth,origin,side,center,receiver,slope,dz,sun,rays);
        radius=result.y;
        visibility=result.x;
    }else if(sun>0.0f){
        // Parallel light PCSS. Search a disk around the receiver. The light
        // cone grows by tan(angular radius) per world unit behind a blocker.
        float reach=clamp(receiver_depth*sun/dz,1.0f,24.0f);
        float blockers=0.0f,separation=0.0f;
        float2 v=float2(1,0);
        for(int k=0;k<16;k++){
            float t=float(k)/15.0f;
            int2 tap=int2(floor(center+0.5f+v*(reach*t*t)));
            float delta=receiver+dot(slope,float2(tap)-center)-shadow_depth(depth,origin,side,tap);
            if(delta>0.0f){separation+=delta;blockers+=1.0f;}
            v=float2(-0.73736888f*v.x-0.67549029f*v.y,0.67549029f*v.x-0.73736888f*v.y);
        }
        radius=min(reach,sun*separation/(max(blockers,1.0f)*dz));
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
            tight+=tap_weight(wx,x)*tap_weight(wy,y)*step(z,shadow_depth(depth,origin,side,p));
        }
        if(radius<=0.75f)return tight;
    }
    if(rays>0)return BLEND(tight,visibility,smoothstep(0.75f,2.0f,radius));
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

#define PAGE_AT(row,col) shadow_lane(HEADER(103+(row)),col)
#define DIRECTORY_PARAM SAMPLE_IMAGE params
#define PAGE_ARG params
/* PAGE BLEND */
// Choose by actual light-space coverage. Reserve a full contact footprint
// around the edge and blend only where both projections are valid.
float2 clipmap_level(SAMPLE_IMAGE params,float3 world) {
    float guard=3.0f/HEADER(92).x;
    float width=HEADER(93).x;
    for(int i=0;i<3;i++){
        int k=17+4*i;
        float4x4 m=COLUMNS(HEADER(k),HEADER(k+1),HEADER(k+2),HEADER(k+3));
        float3 q=TRANSFORM(m,float4(world,1)).xyz;
        float margin=1.0f-max(abs(q.x),abs(q.y));
        if(margin>guard)return float2(float(i),width>0.0f?1.0f-smoothstep(guard,guard+width,margin):0.0f);
    }
    return float2(3,0);
}
float directional_visibility(SAMPLE_IMAGE depth,SAMPLE_IMAGE params,LightingParams frame,
                             float3 world,float3 normal,float curvature,int split) {
    float4x4 matrix=frame.shadow;
    if(HEADER(16).w>0.0f){
        int i=17+4*split;
        matrix=COLUMNS(HEADER(i),HEADER(i+1),HEADER(i+2),HEADER(i+3));
    }
    float3 q=TRANSFORM(matrix,float4(world,1)).xyz;
    if(any(abs(q.xy)>1.0f)||q.z<=0.0f||q.z>=1.0f)return 1.0f;
    // Convert curvature per world unit to curvature per normalized depth.
    if(curvature>0.0f){
        float unit_depth=abs(TRANSFORM(matrix,float4(frame.direction_bias.xyz,0)).z);
        curvature/=max(1e-9f,unit_depth);
    }
    float4 options=HEADER(92);
    int side=int(options.x);
    int grid=max(1,int(HEADER(83).x));
    int2 origin=int2(split%grid,split/grid)*side;
    float2 center=(q.xy*float2(0.5f,-0.5f)+0.5f)*options.x-0.5f;

    // A zero directory entry uses the complete parent. Each child includes
    // the entire PCSS footprint, so a filter never samples the next slot.
    float4 directory=HEADER(102);
    float fade=0.0f,fine=0.0f;
    if(directory.x>0.0f){
        int base=int((directory.y-floor(directory.y))*256.0f);
        int count=base>0?8:4;
        float2 cells=(q.xy*float2(0.5f,-0.5f)+0.5f)*float(count);
        int2 cell=clamp(int2(cells),int2(0,0),int2(count-1,count-1));
        int row=count*split+cell.y;
        float entry=page_entry(params,row,cell.x,base);
        int page=int(entry);
        if(page>0){
            int2 fine_origin=int2(page%grid,page/grid)*side;
            float inner=directory.x/float(count);
            float2 local=(cells-float2(cell))*inner;
            fade=page_blend(params,row,cell,local,inner,entry,base);
            fine=filter_shadow(depth,frame,q.z,normal,curvature,fine_origin,side,
                local+floor(directory.y)-0.5f,shadow_lane(HEADER(91),split)/directory.x,options.y,int(directory.z));
            if(fade>=1.0f)return fine;
        }
    }
    float coarse=filter_shadow(depth,frame,q.z,normal,curvature,origin,side,center,
        shadow_lane(HEADER(91),split)/options.x,options.y,int(directory.z));
    return BLEND(coarse,fine,fade);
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
