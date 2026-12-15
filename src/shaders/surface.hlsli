// Slots and the float table layout are defined in scene3d/pbr/material.rs.
int wrap_coord(int i,int n,uint mode) {
    // Interior taps need no signed division. At a seam fold the negative
    // remainder just once, including for mirrored repeat.
    if(i>=0&&i<n)return i;
    if(mode==0)return clamp(i,0,n-1);
    int period=mode==1?n:2*n;
    // Use unsigned remainders on both paths. DXIL and SPIR-V must
    // agree even for negative tile coordinates and the minimum int.
    int x=i<0?period-1-int(uint(-(i+1))%uint(period)):int(uint(i)%uint(period));
    return x<n?x:period-1-x;
}
#ifdef HAS_BLOCKS
// Static texture operands work even on Vulkan devices without non-uniform
// descriptor indexing. Each input uses its native block decoder.
float4 read_page(PAGES int id,int2 q) {
    switch(id){
        case 0:return READ(PAGE(0),q);
        case 1:return READ(PAGE(1),q);
        case 2:return READ(PAGE(2),q);
        case 3:return READ(PAGE(3),q);
        case 4:return READ(PAGE(4),q);
        case 5:return READ(PAGE(5),q);
        default:return READ(PAGE(6),q);
    }
}
#endif
float4 fetch_map(PAGES SAMPLE_IMAGE pixels,int4 page,int2 p,int4 rect,bool srgb) {
    int x=p.x, y=p.y;
    float4 value;
#ifdef HAS_BLOCKS
    if(rect.x>=16384){
        int2 block=int2(x,y)/page.xy;
        int stride=(rect.z+page.x-1)/page.x;
        int i=rect.y+block.y*stride+block.x;
        int2 local=int2(x,y)-block*page.xy;
        int2 at=int2(i%page.z,i/page.z)*page.xy+local;
        value=read_page(WITH_PAGES rect.x&7,at);
        if((rect.x&8)!=0)value.a=1.0f;
    }else
#endif
    {
        int width=int(dimensions(pixels).x);
        int at=rect.x+rect.y*width+y*rect.z+x;
        // Full atlas pages have power-of-two pitch. All other pages use
        // the exact quotient and remainder, even when a row straddles pages.
        int2 address=(width==16384)?int2(at&16383,at>>14):int2(at%width,at/width);
        value=READ(pixels,address);
    }
    if(srgb)value.rgb=decode_srgb(value.rgb);
    return value;
}
float2 uv_for(SAMPLE_IMAGE params,Varying v,int row,int slot) {
    float4 shift=READ(params,int2(17+slot*4,row));
    float4 cfg=READ(params,int2(18+slot*4,row));
    float2 uv=cfg.z==0.0f?v.uv01.xy:cfg.z==1.0f?v.uv01.zw:cfg.z==2.0f?v.uv23.xy:v.uv23.zw;
    uv*=cfg.xy;
    return shift.xy+float2(shift.z*uv.x-shift.w*uv.y,shift.w*uv.x+shift.z*uv.y);
}
// A footprint has at most two mip rectangles, independent of tap count.
int4 mip_rect(SAMPLE_IMAGE pixels,int4 rect,int4 meta,uint level,bool srgb) {
#ifdef HAS_BLOCKS
    if(rect.x>=16384){
        for(uint i=0;i<level;i++){
            int2 blocks=(rect.zw+meta.xy-1)/meta.xy;
            rect.y+=blocks.x*blocks.y;
            rect.zw=max(rect.zw/2,int2(1,1));
        }
    }else
#endif
    if(level>0) {
        int2 tail=srgb?meta.zw:meta.xy;
        int pitch=int(dimensions(pixels).x);
        int start=tail.y*pitch+tail.x;
        for(uint i=1;i<=level;i++){
            rect.zw=max(rect.zw/2,int2(1,1));
            if(i<level)start+=rect.z*rect.w;
        }
        rect.xy=int2(start%pitch,start/pitch);
    }
    return rect;
}
float4 mip_sample(PAGES SAMPLE_IMAGE pixels,int4 rect,int4 meta,float2 uv,uint flags,bool srgb,bool nearest) {
    float2 pos=uv*float2(rect.zw);
    int2 q=int2(floor(nearest?pos:pos-0.5f));
    uint u=flags%3, w=(flags/3)%3;
    int x=wrap_coord(q.x,rect.z,u), y=wrap_coord(q.y,rect.w,w);
    float4 a=fetch_map(WITH_PAGES pixels,meta,int2(x,y),rect,srgb);
    if(nearest)return a;
    // Wrap each axis once per column/row, not once per texel.
    int right=wrap_coord(q.x+1,rect.z,u), bottom=wrap_coord(q.y+1,rect.w,w);
    float2 t=pos-0.5f-float2(q);
    float4 b=fetch_map(WITH_PAGES pixels,meta,int2(right,y),rect,srgb);
    float4 c=fetch_map(WITH_PAGES pixels,meta,int2(x,bottom),rect,srgb);
    float4 d=fetch_map(WITH_PAGES pixels,meta,int2(right,bottom),rect,srgb);
    return BLEND(BLEND(a,b,t.x),BLEND(c,d,t.x),t.y);
}
float4 mapped(PAGES SAMPLE_IMAGE pixels,SAMPLE_IMAGE params,Varying v,int row,int slot,bool srgb) {
    int4 rect=int4(READ(params,int2(16+slot*4,row)));
    if(rect.z==0)return float4(1,1,1,1);
    uint flags=uint(READ(params,int2(18+slot*4,row)).w);
    float2 uv=uv_for(params,v,row,slot);
    float2 size=float2(rect.zw);
    float2 dx=DX(uv)*size, dy=DY(uv)*size;
#ifdef VISIBILITY_RESOLVE
    if(paged){
        dx=map_derivative(params,row,slot,dx01,dx23)*size;
        dy=map_derivative(params,row,slot,dy01,dy23)*size;
    }
#endif
    // Principal axes of the projected screen pixel in texture space.
    float a=dot(dx,dx), b=dot(dx,dy), c=dot(dy,dy);
    float d=sqrt(max(0.0f,(a-c)*(a-c)+4.0f*b*b));
    float major2=0.5f*(a+c+d);
    int4 meta=int4(READ(params,int2(19+slot*4,row)));
    uint mode=flags/18;
    if(major2<=1.0f||mode<2||max(rect.z,rect.w)==1) {
        bool nearest=major2<=1.0f?(flags/9)%2==1:mode%2==0;
        return mip_sample(WITH_PAGES pixels,rect,meta,uv,flags,srgb,nearest);
    }
    float major=sqrt(major2);
    float minor=max(max(1.0f,major/8.0f),sqrt(max(0.0f,0.5f*(a+c-d))));
    uint count=mode==5 ? uint(ceil(clamp(major/minor,1.0f,8.0f))) : 1;
    float2 axis=abs(b)>1e-8f?normalize(float2(major2-c,b)):(a>=c?float2(1,0):float2(0,1));
    float2 line_step=(axis.x*dx+axis.y*dy)/size;
    float lod=log2(mode==5?minor:major);
    float last=floor(log2(max(size.x,size.y)));
#ifdef HAS_BLOCKS
    if(rect.x>=16384)last=float(meta.w);
#endif
    lod=min(lod,last);
    uint lo=uint(mode<4?floor(lod+0.5f):floor(lod));
    float4 sum=float4(0,0,0,0);
    bool trilinear=mode>=4&&float(lo)<last;
    int4 first=mip_rect(pixels,rect,meta,lo,srgb);
    int4 second=first;
    if(trilinear)second=mip_rect(pixels,rect,meta,lo+1,srgb);
    for(uint tap=0;tap<count;tap++) {
        float2 at=uv+line_step*((float(tap)+0.5f)/float(count)-0.5f);
        float4 v0=mip_sample(WITH_PAGES pixels,first,meta,at,flags,srgb,mode%2==0);
        if(trilinear){
            float4 v1=mip_sample(WITH_PAGES pixels,second,meta,at,flags,srgb,mode%2==0);
            v0=BLEND(v0,v1,lod-float(lo));
        }
        sum+=v0;
    }
    return sum/float(count);
}
struct Basis {float3 t,b;};
Basis basis(float3 n,float3 world,float4 tangent,float2 uv,SAMPLE_IMAGE params,int row,int slot) {
    float3 dx=DX(world),dy=DY(world);
    float2 x=DX(uv),y=DY(uv);
#ifdef VISIBILITY_RESOLVE
    if(paged){
        dx=dxWorld;dy=dyWorld;
        x=slot<0?dx01.xy:map_derivative(params,row,slot,dx01,dx23);
        y=slot<0?dy01.xy:map_derivative(params,row,slot,dy01,dy23);
    }
#endif
    float det=x.x*y.y-x.y*y.x;
    float3 normal_axis=abs(n.y)<0.99f?float3(0,1,0):float3(1,0,0);
    float3 t=tangent.w==0.0f?(dx*y.y-dy*x.y)*sign(det):tangent.xyz;
    Basis result;
    result.t=unit_or(t-n*dot(n,t),normalize(cross(normal_axis,n)));
    float3 b=cross(n,result.t);
    float handedness=tangent.w==0.0f?(dot(b,(dy*x.x-dx*y.x)*sign(det))<0.0f?-1.0f:1.0f):tangent.w;
    result.b=b*handedness;
    return result;
}
float3 perturb(float3 n,Basis frame,float3 tex,float scale) {
    float3 v=(tex*2.0f-1.0f)*float3(scale,scale,1);
    return unit_or(frame.t*v.x+frame.b*v.y+n*v.z,n);
}
float4 decode_radiance(float4 q){
    float t=q.x-q.z;
    return float4(max(float3(t+q.y,q.x+q.z,t-q.y),float3(0,0,0)),1.0f-saturate(q.w));
}
#define MAT(i) READ(params,int2(i,row))
#define HEADER(i) READ(params,int2(i,0))
#define MAP(i) mapped(WITH_PAGES pixels,params,v,row,i,false)
#define COLOR_MAP(i) mapped(WITH_PAGES pixels,params,v,row,i,true)
#define PRESENT(i) (MAT(16+(i)*4).z>0.0f)
// The RGB24 depth alone can be several pixels off in the far field. Recover
// eye depth using the reciprocal residual and form differences in eye-relative
// coordinates. Inverting quantized clip Z here makes flat surfaces self-occlude.
/* CAMERA DEPTH */
struct DepthNeighborhood {
    float3 step_x,step_y,sight;
    float2 range_z;
    float center;
};
float4 relative_sample(DepthNeighborhood basis,float2 offset,float4 d){
    float z=camera_depth(d,basis.range_z);
    float3 delta=(z-basis.center)*basis.sight+z*(basis.step_x*offset.x+basis.step_y*offset.y);
    return float4(delta,depth_error(d,z,basis.range_z));
}
// Estimate near-field horizon occlusion in world units from this view's
// current opaque depth. Empty, off-screen and distant samples never block.
float contact(SAMPLE_IMAGE depth,LightingParams frame,DepthNeighborhood basis,float3 normal,float2 pixel,float radius){
    float span=min(96.0f,radius/max(length(basis.step_y)*basis.center,1e-7f));
    if(span<1.0f)return 1.0f;
    float sum=0.0f;
    for(int i=0;i<8;i++){
        float phi=2.0f*PI_F*(float(i)+0.25f)/8.0f;
        float2 dir=float2(cos(phi),sin(phi));
        float horizon=0.0f;
        for(int k=1;k<=3;k++){
            int2 q=int2(floor(pixel+dir*max(1.0f,span*float(k*k)/9.0f)));
            if(any(q<0)||any(q>=int2(frame.extent.xy)))continue;
            float4 z=READ(depth,q);
            if(z.a==0.0f)continue;
            float4 tap=relative_sample(basis,float2(q)+0.5f-pixel,z);
            float dist=length(tap.xyz);
            float h=(dot(normal,tap.xyz)-tap.w*length(basis.sight)-0.008f*radius)/max(dist,1e-8f);
            horizon=max(horizon,saturate(h)*(1.0f-saturate(dist/radius)));
        }
        sum+=horizon;
    }
    return saturate(1.0f-sum/8.0f);
}
// GPU probe captures and point shadows use the same face order and basis.
float4 probe_read(SAMPLE_IMAGE params,int row,int tap){
    return READ(params,int2(tap%100,row+tap/100));
}
float4 irradiance(SAMPLE_IMAGE params,int row,float3 n){
    return n.x*n.x*probe_read(params,row,384+int(n.x<0.0f))
          +n.y*n.y*probe_read(params,row,386+int(n.y<0.0f))
          +n.z*n.z*probe_read(params,row,388+int(n.z<0.0f));
}
float4 reflection_probe(SAMPLE_IMAGE params,int row,float3 ray){
    float3 a=abs(ray);
    int axis=a.x>=a.y&&a.x>=a.z?0:(a.y>=a.z?1:2);
    float3 forward=float3(0,0,0);
    forward[axis]=ray[axis]<0.0f?-1.0f:1.0f;
    float3 up=axis==1?float3(0,0,1):float3(0,1,0);
    int start=(axis*2+int(ray[axis]<0.0f))*64;
    float2 uv=clamp(3.5f+4.0f*float2(dot(cross(forward,up),ray),-dot(up,ray))/max(a[axis],1e-6f),0.0f,7.0f);
    int2 lo=int2(uv);
    int2 hi=min(lo+1,int2(7,7));
    float2 t=uv-float2(lo);
    return BLEND(BLEND(probe_read(params,row,start+lo.y*8+lo.x),probe_read(params,row,start+lo.y*8+hi.x),t.x),
        BLEND(probe_read(params,row,start+hi.y*8+lo.x),probe_read(params,row,start+hi.y*8+hi.x),t.x),t.y);
}
float3 local_indirect(SAMPLE_IMAGE params,float3 world,float3 n,float3 ray,float rough,Lobe s,float nv,float ao,float3 background){
    float4 bounds=HEADER(88);
    if(bounds.w==0.0f)return background;
    float4 upper=HEADER(89);
    float2 gain=HEADER(90).xy;
    float3 uv=(world-bounds.xyz)/(upper.xyz-bounds.xyz);
    if(any(uv<0.0f)||any(uv>1.0f))return background;
    int side=int(upper.w);
    float3 grid=uv*float(side-1);
    int3 lo=min(int3(grid),int3(side-2,side-2,side-2));
    float3 t=grid-float3(lo);
    float4 diffuse=float4(0,0,0,0),spec=diffuse;
    float3 far_face=BLEND(bounds.xyz,upper.xyz,step(float3(0,0,0),ray));
    float3 hit=abs(far_face-world)/max(abs(ray),float3(1e-6f,1e-6f,1e-6f));
    float3 reflected=world+ray*min(hit.x,min(hit.y,hit.z));
    float total=0.0f;
    for(int i=0;i<8;i++){
        int3 corner=int3(i&1,(i>>1)&1,(i>>2)&1);
        float3 f=BLEND(1.0f-t,t,float3(corner));
        float w=f.x*f.y*f.z;
        int3 p=lo+corner;
        int row=int(bounds.w)+4*(p.x+side*(p.y+side*p.z));
        float3 center=BLEND(bounds.xyz,upper.xyz,float3(p)/float(side-1));
        if(HEADER(90).z>0.0f){
            float3 delta=world-center;
            // Match the CPU reference and the secondary probe lookup.
            float dist=length(delta);
            float3 dir=delta/max(dist,1.e-10f);
            float limit=1.0f;
            float4 m=float4(0,0,0,0);
            for(uint axis=0u;axis<3u;axis++){
                float axisWeight=dist<1.e-10f?float(axis==0u):dir[axis]*dir[axis];
                float4 tap=probe_read(params,row,390+2*int(axis)+int(delta[axis]<0.0f));
                m+=axisWeight*tap;
                limit=min(limit,axial_visibility(tap.xyz,abs(delta[axis])/length(upper.xyz-bounds.xyz),axisWeight));
            }
            float excess=max(0.0f,dist/length(upper.xyz-bounds.xyz)-m.x);
            float variance=max(1.e-6f,m.y-m.x*m.x);
            float vis=min(limit,variance/(variance+excess*excess));
            float facing=dist<1.e-10f?1.0f:max(0.0f,1.0f-dot(dir,n))*0.5f;
            w*=vis*vis*vis*m.a*facing*facing;
            total+=w;
        }
        if(gain.x>0.0f)diffuse+=w*irradiance(params,row,n);
        if(gain.y>0.0f){
            float4 sharp=reflection_probe(params,row,reflected-center);
            spec+=w*BLEND(sharp,irradiance(params,row,ray),rough*rough);
        }
    }
    if(HEADER(90).z>0.0f){
        diffuse/=max(1.e-4f,total);
        spec/=max(1.e-4f,total);
    }
    if(HEADER(15).w==6.0f)return diffuse.rgb*gain.x;
    float3 f=surface_f(s,nv);
    float3 kd=s.albedo*(1.0f-f);
    float3 replaced=(kd*diffuse.w*gain.x+f*spec.w*gain.y)/max(kd+f,float3(1e-5f,1e-5f,1e-5f));
    return background*(1.0f-saturate(replaced))+ao*(diffuse.rgb*kd*gain.x+spec.rgb*f*gain.y);
}
// Analytic cosine integral over a visible horizon arc in one slice.
float arc(float h,float n){
    return 0.25f*(cos(n)-cos(2.0f*h-n)+2.0f*h*sin(n));
}
float gtao(SAMPLE_IMAGE depth,LightingParams frame,DepthNeighborhood basis,float3 n,float3 eye,float2 pixel,float radius){
    int2 p=int2(pixel);
    float3 pixel_x=basis.step_x*basis.center;
    float3 pixel_y=basis.step_y*basis.center;
    float reach=clamp(radius/max(length(pixel_x),1e-7f),1.0f,96.0f);
    if(radius<length(pixel_x))return 1.0f;
    float sum=0.0f,full=0.0f;
    for(int slice=0;slice<6;slice++){
        float a=float(slice)*0.523598776f;
        float2 axis=float2(cos(a),sin(a));
        float3 along=pixel_x*axis.x+pixel_y*axis.y;
        float3 side=normalize(along-eye*dot(along,eye));
        float2 projected=float2(dot(n,eye),dot(n,side));
        float weight=length(projected);
        if(weight<0.0001f)continue;
        float angle=atan2(projected.y,max(projected.x,0.00001f));
        for(int k=0;k<2;k++){
            float sign_k=k==0?-1.0f:1.0f;
            float tilt=sign_k*angle;
            float limit=1.570796327f+tilt;
            float horizon=cos(limit);
            for(int i=1;i<=6;i++){
                float t=float(i)/6.0f;
                int2 q=p+int2(round(axis*sign_k*(1.0f+t*t*(reach-1.0f))));
                if(any(q<0)||any(q>=int2(frame.extent.xy)))break;
                float4 sample_z=READ(depth,q);
                if(sample_z.a==0.0f)continue;
                float4 tap=relative_sample(basis,float2(q)+0.5f-pixel,sample_z);
                float3 d=tap.xyz;
                // Rounded sample locations can fall outside the slice. A
                // coplanar neighbor can never lift the actual horizon.
                if(dot(d,n)<=tap.w*length(basis.sight))continue;
                float dist=length(d);
                if(dist<1e-6f||dist>=radius)continue;
                float fade=1.0f-smoothstep(0.4f*radius,radius,dist);
                float h=dot(d,eye)/dist-0.025f;
                horizon=max(horizon,BLEND(cos(limit),h,fade));
            }
            sum+=weight*arc(acos(clamp(horizon,-1.0f,1.0f)),tilt);
            full+=weight*arc(limit,tilt);
        }
    }
    return full>0.0001f?saturate(sum/full):1.0f;
}
/* SHADOWS */
// The largest component selects one of the six 90-degree projections.
// Compute the same perspective z/w as the caster before comparing PCF taps.
float local_pcf(SAMPLE_IMAGE depth,LightingParams frame,int grid,int base_tile,float3 delta,float range,float nl){
    float3 m=abs(delta);
    int axis=(m.x>=m.y&&m.x>=m.z)?0:((m.y>=m.z)?1:2);
    float z=m[axis];
    float near_z=range*0.001f;
    if(z<=near_z)return 1.0f;
    int face=axis*2+int(delta[axis]<0.0f);
    float3 forward=float3(0,0,0);
    forward[axis]=delta[axis]<0.0f?-1.0f:1.0f;
    float3 up=axis==1?float3(0,0,1):float3(0,1,0);
    float2 uv=float2(dot(cross(forward,up),delta),-dot(up,delta))*(0.5f/z)+0.5f;
    int tile=base_tile+face;
    int2 span=int2(dimensions(depth))/grid;
    int2 origin=int2(tile%grid,tile/grid)*span;
    int2 pixel=min(int2(saturate(uv)*float2(span)),span-1);
    float slope=sqrt(saturate(1.0f-nl*nl))/max(0.15f,nl);
    float bias=frame.direction_bias.w+(0.6f+1.5f*slope)/float(min(span.x,span.y));
    float receiver=(1.0f-near_z*(1.0f+bias)/z)/0.999f;
    float lit=0.0f;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 p=clamp(pixel+int2(x,y),int2(0,0),span-1);
        float4 sample_z=READ(depth,origin+p);
        if(sample_z.a==0.0f||receiver<=unpack_depth(sample_z))lit+=1.0f;
    }
    return lit/9.0f;
}
float4 raster_depth(uint code,float clip_w,float2 range_z) {
    float a=1.0f;
    if(range_z.x>0.0f){
        // Alpha zero means empty. Use the other 255 codes to preserve
        // sub-texel reciprocal depth for secondary rays and ambient occlusion.
        float base=float(16777215u-code)/16777215.0f*range_z.x+range_z.y;
        float error=(1.0f/clip_w-base)*(16777215.0f/range_z.x);
        a=clamp(128.0f+error*8.0f,1.0f,255.0f)/255.0f;
    }
    return float4(float3(code&255,(code>>8)&255,code>>16)/255.0f,a);
}
float4 surface(PAGES Varying v,bool front,float4 info,float3 scale,SAMPLE_IMAGE pixels,SAMPLE_IMAGE params,
               SAMPLE_IMAGE sky,SAMPLE_IMAGE shadows,SAMPLE_IMAGE bg,SAMPLE_IMAGE camera_z,SAMPLE_IMAGE previous_z
#ifdef RECONSTRUCTION_GUIDES
               ,out float4 diffuse_guide,out float4 specular_guide
#endif
               ) {
#ifdef RECONSTRUCTION_GUIDES
    diffuse_guide=specular_guide=float4(0,0,0,1);
    info.y=8.0f;
#endif
    if(info.y==1.0f && info.w>0.0f){
        int grid=int(HEADER(83).x);
        int2 tile=int2(v.position.xy)/int(HEADER(92).x);
        if(any(tile>=grid) || tile.x+grid*tile.y+1!=int(info.w)){REJECT;}
    }
    int row=int(info.x);
    float4 factors=MAT(1);
    uint flags=uint(factors.w);
    bool back=front==(info.z<0.0f);
    if(HEADER(97).y>0.0f)back=!back;
    if(back&&(flags&1)==0){REJECT;}
    // A matching single-sample prepass already resolved MASK holes. Skip
    // hidden surfaces before sampling any material maps or evaluating lights.
    if(info.w>0.0f && (info.y==0.0f || info.y==3.0f || info.y>=8.0f)){
        float4 nearest=READ(camera_z,int2(v.position.xy));
        if(nearest.a>0.0f && v.position.z>unpack_depth(nearest)+2.0f/16777215.0f){REJECT;}
    }
    // Opaque coverage and motion are independent of every texture map.
    // Keep alpha sampling on the MASK and BLEND paths only.
    if(factors.z<0.0f && (flags&4)==0){
        if(info.y==1.0f){
            uint z24=uint(round(saturate(v.position.z)*16777215.0f));
            return raster_depth(z24,v.clip_w,HEADER(101).xy);
        }
        if(info.y==6.0f){
            uint id=uint(info.w);
            return float4(float3(id&255,(id>>8)&255,id>>16)/255.0f,1);
        }
        if(info.y==7.0f)return v.delta/v.clip_w;
    }
    // Normals for opaque, fixed materials depend only on normal and
    // roughness maps. MASK, graph instructions and RR still need base color.
    float4 base=float4(1,1,1,1);
#if defined(FIXED_MATERIAL) && !defined(RECONSTRUCTION_GUIDES)
    if(info.y!=8.0f || factors.z>=0.0f || (flags&4)!=0)
#endif
        base=MAT(0)*COLOR_MAP(0)*v.color;
    float alpha=(flags&4)!=0?base.a:1.0f;
    if(base.a<factors.z||alpha<=0.0f){REJECT;}
    // Transparent composites have no unique velocity. Mark them reactive.
    // Interpolate both quantities with the same perspective weights. The
    // ratio is delta_clip/current_w independent of the backend's position.w.
    if(info.y==7.0f)return v.delta/v.clip_w;
    if(info.y==6.0f){
        if((flags&4)!=0) return float4(1,0,0,0);
        uint slot=uint(info.w);
        return float4(float3(slot&255,(slot>>8)&255,slot>>16)/255.0f,1);
    }
    uint z=uint(round(saturate(v.position.z)*16777215.0f));
    if(info.y>=4.0f && info.y<=5.0f){
        int2 q=int2(v.position.xy);
        float4 opaque=READ(camera_z,q);
        if(opaque.a>0.0f && z>=uint(round(unpack_depth(opaque)*16777215.0f))){REJECT;}
        if(info.w>0.0f){
            float4 prior=READ(previous_z,q);
            if(prior.a==0.0f || z<=uint(round(unpack_depth(prior)*16777215.0f))){REJECT;}
        }
    }
    if(info.y==1.0f||info.y==5.0f) {
        return raster_depth(z,v.clip_w,HEADER(101).xy);
    }
    LightingParams frame;
    frame.inverse_camera=COLUMNS(HEADER(0),HEADER(1),HEADER(2),HEADER(3));
    frame.shadow=COLUMNS(HEADER(4),HEADER(5),HEADER(6),HEADER(7));
    frame.eye_exposure=HEADER(12);
    frame.direction_bias=HEADER(13);
    frame.intensity=HEADER(14);
    frame.extent=uint4(HEADER(15));
    float2 uv=v.position.xy/float2(frame.extent.xy);
    // Perspective interpolation supplies eye depth without inverting
    // raster Z. The ray basis also includes jitter and planar mirroring.
    float2 ndc=uv*float2(2,-2)+float2(-1,1);
    float3 sight=HEADER(98).xyz*ndc.x+HEADER(99).xyz*ndc.y+HEADER(100).xyz;
    float3 world=frame.eye_exposure.xyz+v.clip_w*sight;
    if(HEADER(97).y>0.0f && world.y<HEADER(95).x){REJECT;}
    float3 eye=normalize(frame.eye_exposure.xyz-world);
    float3 geom=unit_or(v.normal,float3(0,0,1));
    Basis basis0=basis(geom,world,v.tangent,PRESENT(2)?uv_for(params,v,row,2):v.uv01.xy,params,row,PRESENT(2)?2:-1);
    float3 n=PRESENT(2)?perturb(geom,basis0,MAP(2).rgb,MAT(3).x):geom;
    if(back)n=-n;
    bool sg=(flags&8)!=0;
    float4 mr=mapped(WITH_PAGES pixels,params,v,row,1,sg);
    float metal=sg?0.0f:factors.x*mr.b;
    float rough=sg?1.0f-(1.0f-factors.y)*mr.a:factors.y*mr.g;
    // Instructions are validated on the host. Register zero means that the
    // corresponding PBR channel retains its original maps and vertex factors.
    float3 custom_emission=float3(0,0,0);
    bool replace_emission=false;
#ifndef FIXED_MATERIAL
    int program_size=int(MAT(12).x);
    if(program_size>0){
        float3 reg[25];
        reg[0]=float3(0,0,0);
        for(int ip=1;ip<=program_size;ip++){
            float4 instruction=MAT(95+ip);
            int op=int(instruction.x);
            float3 value=instruction.yzw;
            if(op>0){
                float3 a=reg[int(instruction.y)],b=reg[int(instruction.z)],c=reg[int(instruction.w)];
                if(op==1)value=base.rgb;
                else if(op==2)value=float3(v.uv01.xy,0);
                else if(op==3)value=world;
                else if(op==4)value=n;
                else if(op==5)value=a+b;
                else if(op==6)value=a-b;
                else if(op==7)value=a*b;
                else if(op==8)value=a*sign(b)/max(abs(b),float3(0.000001f,0.000001f,0.000001f));
                else if(op==9)value=BLEND(a,b,c);
                else if(op==10)value=sin(a);
                else if(op==11)value=a-floor(a);
                else if(op==12){
                    float parity=floor(a.x)+floor(a.y);
                    value=float3(1,1,1)*(parity-2*floor(parity*0.5f));
                }else if(op==13)value=float3(1,1,1)*dot(a,b);
                else if(op==14)value=abs(a);
                else if(op==15)value=saturate(a);
                else if(op==16)value=a.xxx;
                else if(op==17)value=a.yyy;
                else if(op==18)value=a.zzz;
                else if(op==19){
                    float3 t=saturate((c-a)*sign(b-a)/max(abs(b-a),float3(0.000001f,0.000001f,0.000001f)));
                    value=t*t*(3.0f-2.0f*t);
                }
            }
            reg[ip]=clamp(value,-65504.0f,65504.0f);
        }
        int4 pins=int4(MAT(13));
        if(pins.x>0)base.rgb=saturate(reg[pins.x]);
        if(pins.y>0&&!sg)metal=saturate(reg[pins.y].x);
        if(pins.z>0)rough=saturate(reg[pins.z].x);
        if(pins.w>0){
            replace_emission=true;
            custom_emission=max(reg[pins.w],float3(0,0,0));
        }
    }
#endif
#ifdef RECONSTRUCTION_GUIDES
    float4 guide_normal=float4(n*0.5f+0.5f,rough);
    if((flags&2)!=0)return guide_normal;
#else
    if(info.y==8.0f)return float4(n*0.5f+0.5f,rough);
    uint debug=frame.extent.w;
    if(debug==1)return float4(encode_color(base.rgb)*alpha,alpha);
    if(debug==2)return float4(n*0.5f+0.5f,1);
    if(debug==3)return float4(rough,rough,rough,1);
    if(debug==4)return float4(metal,metal,metal,1);
    if(debug==5)return float4(v.position.zzz,1);
    if(debug>=7u){
        if(debug==11u){
            // A deterministic proxy for source-level work. This is not
            // occupancy or timing; the latter comes from the pass profiler.
            float work=MAT(12).y;
            return float4(saturate(work*2.0f),1.0f-abs(work*2.0f-1.0f),saturate(1.0f-work*2.0f),1);
        }
#ifdef VISIBILITY_RESOLVE
        if(paged){
            if(debug==7u){
                uint hash=(page_debug&65535u)*2654435769u+191620547u;
                return float4(0.2f+0.8f*float3(hash&255u,(hash>>8)&255u,(hash>>16)&255u)/255.0f,1);
            }
            if(debug==9u)return (page_debug&8388608u)!=0u?float4(1,0.58f,0.13f,1):float4(0.08f,0.83f,0.75f,1);
            float t=debug==8u?float((page_debug>>16)&127u)/6.0f:float(fragment_count-1u)/5.0f;
            t=saturate(t);
            return float4(BLEND(float3(0.11f,0.56f,0.97f),float3(1,0.22f,0.05f),t)+
                float3(0,0.45f,0)*4.0f*t*(1.0f-t),1);
        }
#endif
        return float4(0.22f,0.24f,0.28f,1);
    }
    if((flags&2)!=0 && debug!=6) {
        if(info.y>=3.0f)return float4(base.rgb*alpha,alpha);
        if(info.y==2.0f)return float4(log2(1.0f+base.rgb)/16.0f,1);
        return float4(encode_color(base.rgb)*alpha,alpha);
    }
#endif
    float nv=max(dot(n,eye),1e-4f);
#ifndef RECONSTRUCTION_GUIDES
    float3 l=frame.direction_bias.xyz;
    float nl=saturate(dot(n,l));
    float ao=1.0f+MAT(3).y*(MAP(3).r-1.0f);
    float4x4 projection=COLUMNS(HEADER(8),HEADER(9),HEADER(10),HEADER(11));
    // Occlusion attenuates indirect light only. A fullscreen multiply also
    // darkens emission and double-counts shadows on direct lighting.
    float horizon_radius=HEADER(83).y;
    if(horizon_radius>0.0f || HEADER(16).x>0.0f){
        DepthNeighborhood neighborhood;
        neighborhood.step_x=HEADER(98).xyz*(2.0f/float(frame.extent.x));
        neighborhood.step_y=HEADER(99).xyz*(-2.0f/float(frame.extent.y));
        neighborhood.sight=sight;
        neighborhood.range_z=HEADER(101).xy;
        neighborhood.center=v.clip_w;
        if(horizon_radius>0.0f)ao*=gtao(camera_z,frame,neighborhood,n,eye,v.position.xy,horizon_radius);
        else ao*=contact(camera_z,frame,neighborhood,back?-geom:geom,v.position.xy,HEADER(16).x);
    }
    bool prepared=HEADER(16).y>0.0f;
    float env=frame.intensity.w*ao;
#endif
    float ior=MAT(3).z;
    float r=(ior-1.0f)/(ior+1.0f);
    float3 spec=sg?mr.rgb*MAT(4).rgb:saturate(r*r*MAT(4).rgb*COLOR_MAP(6).rgb);
    float transmission=MAT(8).z*MAP(15).r;
    float diffuse_t=MAT(10).a*MAP(18).a;
    Lobe s;
    s.f0=BLEND(spec,base.rgb,metal);
    s.weight=BLEND(MAT(4).a*MAP(5).a,1.0f,metal);
    s.albedo=base.rgb*(1.0f-metal)*(1.0f-transmission)*(1.0f-diffuse_t);
    float film_nm=BLEND(MAT(7).z,MAT(7).w,MAP(14).g);
    s.coating=float3(film_nm>0.0f?MAT(7).x*MAP(13).r:0.0f,MAT(7).y,film_nm);
#ifdef RECONSTRUCTION_GUIDES
    diffuse_guide=float4(s.albedo,1);
    specular_guide=float4(surface_f(s,nv),1);
    return guide_normal;
#else
    float3 coat_n=geom;
    if(MAT(5).x>0.0f && PRESENT(9))
        coat_n=perturb(geom,basis(geom,world,v.tangent,uv_for(params,v,row,9),params,row,9),MAP(9).rgb,MAT(5).z);
    if(back)coat_n=-coat_n;
    float3 aniso=PRESENT(12)?MAP(12).rgb:float3(1,0.5f,1);
    float strength=MAT(8).x*aniso.b;
    float2 dir=aniso.rg*2.0f-1.0f;
    float angle=MAT(8).y+(dot(dir,dir)>1e-8f?atan2(dir.y,dir.x):0.0f);
    // The finite environment quadrature must not rotate with unused UVs.
    // Match indirect_light's world-space frame for isotropic materials.
    float3 axis=abs(n.y)<0.999f?float3(0,1,0):float3(1,0,0);
    s.t=normalize(cross(axis,n));
    if(strength>0.0f) {
        float3 t=cos(angle)*basis0.t+sin(angle)*basis0.b;
        s.t=unit_or(t-n*dot(t,n),s.t);
    }
    s.b=cross(n,s.t);
    s.ay=rough*rough;
    s.ax=BLEND(s.ay,1.0f,strength*strength);
    float3 delta=unit_or(eye+l,n)-n;
    s.footprint=max(1e-8f,HEADER(97).x*0.5f*max(length(DX(delta)),length(DY(delta))));
    float er=sqrt(0.5f*(s.ax+s.ay));
    float2 directional=ggx_energy(pixels,nv,er);
    float avg=directional.y;
    float3 favg=s.weight*(s.f0+(1.0f-s.f0)/21.0f);
    float3 fms=favg*favg*avg/max(1.0f-favg*(1.0f-avg),1e-6f);
    s.multiple=fms*(1.0f-directional.x)/max(1.0f-avg,1e-5f);
    float3 ms=s.multiple*((1.0f-ggx_energy(pixels,nl,er).x)*nl/PI_F);
    float shadowing=1.0f;
    int grid=int(HEADER(83).x);
    bool traced=(info.y==0.0f || info.y==3.0f) && HEADER(97).z>0.0f;
    int2 pixel=int2(v.position.xy);
    int2 row_step=int2(0,int(frame.extent.y));
    uint ray_mask=traced?uint(HEADER(97).z):0u;
    if((ray_mask&1u)!=0u && HEADER(92).w==0.0f){
        int row_count=int((ray_mask>>2)&1u)+int((ray_mask>>1)&1u);
        shadowing=READ(previous_z,pixel+row_step*row_count).x;
        if(HEADER(97).w>0.0f)shadowing*=shadowing;
    }else if(frame.direction_bias.w>=0.0f){
        bool cascaded=HEADER(16).w>0.0f;
        float zeye=dot(HEADER(34),float4(world,1));
        float4 splits=HEADER(33);
        int index=cascaded?int(zeye>splits.x)+int(zeye>splits.y)+int(zeye>splits.z):0;
        // Differentiate the interpolated mesh normals, never a normal map.
        // Hard faces have constant normals. On convex arcs the facet plane
        // changes abruptly even where vertex normals agree across the edge.
        float3 plane_x=DX(world),plane_y=DY(world);
#ifdef VISIBILITY_RESOLVE
        if(paged){plane_x=dxWorld;plane_y=dyWorld;}
#endif
        float3 plane=unit_or(cross(plane_x,plane_y),geom);
        float3 receiver_normal=dot(plane,back?-geom:geom)<0.0f?-plane:plane;
        float3 smooth_normal=back?-geom:geom;
        float3 nx=DX(smooth_normal),ny=DY(smooth_normal);
        float variation=dot(nx,nx)+dot(ny,ny);
        float bending=dot(nx,plane_x)+dot(ny,plane_y);
        float curvature=max(0.0f,bending)/max(1e-12f,dot(plane_x,plane_x)+dot(plane_y,plane_y));
#ifdef VISIBILITY_RESOLVE
        // Neighbour pixels of a visibility buffer may belong to another primitive.
        if(paged)curvature=0.0f;
#endif
        if(variation<1e-12f || dot(smooth_normal,receiver_normal)<0.7f)curvature=0.0f;
        float3 footprint_normal=curvature>0.0f?smooth_normal:receiver_normal;
        bool clipmap=HEADER(16).w>1.5f;
        float2 level=clipmap?clipmap_level(params,world):float2(float(index),0);
        index=int(level.x);
        shadowing=directional_visibility(shadows,params,frame,world,footprint_normal,curvature,index);
        float width=HEADER(93)[index];
        float fade=level.y;
        if(!clipmap&&index<3&&width>0.0f)fade=smoothstep(splits[index]-width,splits[index],zeye);
        if(fade>0.0f){
            shadowing=BLEND(shadowing,directional_visibility(shadows,params,frame,world,footprint_normal,curvature,index+1),fade);
        }
        if(HEADER(92).z>0.0f && shadowing>0.0f)
            shadowing*=contact_visibility(camera_z,params,frame,projection,world,receiver_normal,HEADER(92).z);
        if(HEADER(92).w>0.0f){
            float3 tint=0.6f+0.4f*cos(float3(0,2,4)+1.57f*(float(index)+fade));
            return float4(tint*(0.25f+0.75f*shadowing)*alpha,alpha);
        }
    }
    float3 direct=frame.intensity.xyz*shadowing;
    float3 sum=direct*(ggx(s,n,eye,l,nl,nv)+ms);
    float3 indirect=float3(0,0,0);
    if(debug==6){
        float3 field=local_indirect(params,world,n,reflect(-eye,n),er,s,nv,ao,indirect);
        return display_color(float4(field,1),frame.eye_exposure.w);
    }
    if(env>0.0f)indirect=env*sky_light(sky,pixels,s,n,eye,nv,frame.extent.z,er,prepared);
    float3 bounce=local_indirect(params,world,n,reflect(-eye,n),er,s,nv,ao,indirect);
    if((ray_mask&6u)!=0u){
        // Replace only the fraction of the environment intercepted by
        // geometry. Residual misses keep the existing IBL or probe sample.
        float4 diffuse_ray=float4(0,0,0,0),spec_ray=diffuse_ray;
        if((ray_mask&2u)!=0u)spec_ray=READ(previous_z,pixel+row_step*int((ray_mask>>2)&1u));
        if((ray_mask&4u)!=0u)diffuse_ray=READ(previous_z,pixel);
        if(HEADER(97).w>0.0f){
            // REBLUR returns YCoCg and normalized distance. Allow distant
            // lighting to approach the environment as the hit leaves range.
            if((ray_mask&2u)!=0u)spec_ray=decode_radiance(spec_ray);
            if((ray_mask&4u)!=0u)diffuse_ray=decode_radiance(diffuse_ray);
        }else spec_ray.w=spec_ray.w>0.0f?1.0f:0.0f;
        float3 f=surface_f(s,nv);
        float3 kd=s.albedo*(1.0f-f);
        float3 replaced=(kd*diffuse_ray.w+f*spec_ray.w)/max(kd+f,float3(1.e-5f,1.e-5f,1.e-5f));
        bounce=bounce*(1.0f-saturate(replaced))+ao*(kd*diffuse_ray.rgb+f*spec_ray.rgb);
    }
    sum+=bounce;
    float retro=MAT(5).w*MAP(17).r;
    if(retro>0.0f){
        float3 rv=reflect(-eye,n);
        float3 reverse_light=direct*(ggx(s,n,rv,l,nl,nv)+ms);
        if(env>0.0f)reverse_light+=env*sky_light(sky,pixels,s,n,rv,nv,frame.extent.z,er,prepared);
        sum=BLEND(sum,reverse_light,retro);
    }
    float3 emitted=MAT(2).rgb*MAT(2).w*COLOR_MAP(4).rgb;
    if(replace_emission)emitted=custom_emission;
    float3 energy=(1.0f-surface_f(s,nv))*(1.0f-metal);
    float thickness=MAT(8).w*MAP(16).g;
    float3 ray=refract(-eye,n,1.0f/max(ior,1.0f));
    float path=thickness*length(ray*scale);
    float3 attenuation=path>0.0f?exp(log(max(MAT(9).rgb,1e-12f))*(path*MAT(9).w)):float3(1,1,1);
    float scatter=1.0f-exp(-path*MAT(11).w);
    if(transmission>0.0f){
        float3 tr=refracted(bg,sky,projection,world,ray,path,env,rough,prepared);
        float spread=max(ior-1.0f,0.0f)*0.025f*MAT(3).w;
        if(spread>0.0f){
            float3 red=refract(-eye,n,1.0f/max(ior-spread,1.0f));
            float3 blue=refract(-eye,n,1.0f/(ior+spread));
            tr.r=refracted(bg,sky,projection,world,red,path,env,rough,prepared).r;
            tr.b=refracted(bg,sky,projection,world,blue,path,env,rough,prepared).b;
        }
        sum+=energy*transmission*base.rgb*attenuation*tr*(1.0f-scatter);
    }
    float3 backlight=frame.intensity.xyz*(saturate(-dot(n,l))/PI_F)+env*(prepared?panorama(sky,-n,64,int2(256,256)):environment(sky,-n));
    // Derivatives are only defined outside divergent light attenuation branches.
    // Evaluate all material maps once and reuse their values across the lights.
    float3 through=energy*diffuse_t*(1.0f-transmission)*MAT(10).rgb*COLOR_MAP(19).rgb;
    sum+=through*backlight*attenuation*(1.0f-scatter);
    sum+=energy*scatter*MAT(11).rgb*attenuation*(backlight+direct*nl/PI_F);
    float3 sheen=MAT(6).rgb*COLOR_MAP(10).rgb;
    float sr=MAT(6).w*MAP(11).a;
    if(any(sheen>0.0f)){
        float nh=saturate(dot(n,unit_or(eye+l,n)));
        float rim=pow(1.0f-saturate(nv),5.0f)*(1.0f-0.5f*sr);
        sum=sum*(1.0f-rim*max(max(sheen.x,sheen.y),sheen.z))+sheen*(direct*cloth(sr,nh,nv,nl)+env*rim*filtered_sky(sky,reflect(-eye,n),prepared?sr:-1.0f));
    }
    sum+=emitted;
    float coat=MAT(5).x*MAP(7).r;
    float cr=max(0.045f,MAT(5).y*MAP(8).g);
    if(coat>0.0f){
        float cnv=max(dot(coat_n,eye),1e-4f),cnl=saturate(dot(coat_n,l));
        float3 f0=float3(0.04f,0.04f,0.04f),black=float3(0,0,0);
        float a2=cr*cr*cr*cr;
        float3 layer=cnl>0.0f?direct*direct_light(black,f0,coat_n,eye,l,cnv,cnl,a2):black;
        if(env>0.0f){
            if(prepared){
                float2 ab=split_brdf(sky,cnv,cr);
                layer+=env*filtered_sky(sky,reflect(-eye,coat_n),cr)*(f0*ab.x+ab.y);
            }else layer+=env*indirect_light(sky,black,f0,coat_n,eye,cnv,a2,frame.extent.z);
        }
        sum=sum*(1.0f-coat*fresnel(f0,cnv))+coat*layer;
    }
    // Additional punctual sources share the primary BRDF, including the
    // backward diffuse, retroreflective, sheen and clearcoat responses.
    for(int index=0;index<int(HEADER(16).z);index++){
        int offset=35+3*index;
        float4 source=HEADER(offset),power=HEADER(offset+1),cone=HEADER(offset+2);
        float3 incident=source.xyz;
        float3 intensity=power.rgb;
        if(source.w>0.0f){
            float3 delta_light=source.xyz-world;
            float dist2=dot(delta_light,delta_light);
            if(dist2>=source.w*source.w || dist2<1e-12f)continue;
            incident=delta_light/sqrt(dist2);
            float d=dist2/(source.w*source.w);
            intensity*=saturate(1.0f-d*d)/max(dist2,1e-6f);
            if(power.w>=0.0f){
                float angular=saturate((dot(cone.xyz,-incident)-cone.w)/(power.w-cone.w));
                intensity*=angular*angular;
            }
        }
        float cosine=saturate(dot(n,incident));
        float3 extra=ggx(s,n,eye,incident,cosine,nv);
        if(retro>0.0f)extra=BLEND(extra,ggx(s,n,reflect(-eye,n),incident,cosine,nv),retro);
        extra+=s.multiple*((1.0f-ggx_energy(pixels,cosine,er).x)*cosine/PI_F);
        float back_cosine=saturate(-dot(n,incident))/PI_F;
        extra+=through*back_cosine*attenuation*(1.0f-scatter);
        extra+=energy*scatter*MAT(11).rgb*attenuation*(back_cosine+cosine/PI_F);
        if(any(sheen>0.0f)){
            float rim=pow(1.0f-saturate(nv),5.0f)*(1.0f-0.5f*sr);
            extra=extra*(1.0f-rim*max(max(sheen.x,sheen.y),sheen.z))+sheen*cloth(sr,saturate(dot(n,unit_or(eye+incident,n))),nv,cosine);
        }
        if(coat>0.0f){
            float cnv=max(dot(coat_n,eye),1e-4f),cnl=saturate(dot(coat_n,incident));
            float3 f0=float3(0.04f,0.04f,0.04f),black=float3(0,0,0);
            float3 layer=cnl>0.0f?direct_light(black,f0,coat_n,eye,incident,cnv,cnl,cr*cr*cr*cr):black;
            extra=extra*(1.0f-coat*fresnel(f0,cnv))+coat*layer;
        }
        int first_tile=int(HEADER(84+index/4)[index%4]);
        if(first_tile>0)intensity*=local_pcf(shadows,frame,grid,first_tile,world-source.xyz,source.w,cosine);
        sum+=intensity*extra;
    }
    if(info.y==2.0f)return float4(log2(1.0f+min(sum,65504.0f))/16.0f,1);
    if(info.y>=3.0f)return float4(min(sum,65504.0f)*alpha,alpha);
    return display_color(float4(sum,alpha),frame.eye_exposure.w);
#endif
}
