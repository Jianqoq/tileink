// Slots and the float table layout are defined in scene3d/pbr/material.rs.
int wrap_coord(int i,int n,uint mode) {
    if(mode==0)return clamp(i,0,n-1);
    int period=mode==1?n:2*n;
    int x=((i%period)+period)%period;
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
float4 fetch_map(PAGES SAMPLE_IMAGE pixels,int4 page,int2 p,int4 rect,uint flags,bool srgb) {
    int x=wrap_coord(p.x,rect.z,flags%3);
    int y=wrap_coord(p.y,rect.w,(flags/3)%3);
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
        value=READ(pixels,int2(at%width,at/width));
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
float4 mip_sample(PAGES SAMPLE_IMAGE pixels,int4 rect,int4 meta,float2 uv,uint level,uint flags,bool srgb,bool nearest) {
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
    float2 pos=uv*float2(rect.zw);
    if(nearest)return fetch_map(WITH_PAGES pixels,meta,int2(floor(pos)),rect,flags,srgb);
    float2 lo=floor(pos-0.5f);
    float2 t=pos-0.5f-lo;
    int2 q=int2(lo);
    float4 a=fetch_map(WITH_PAGES pixels,meta,q,rect,flags,srgb), b=fetch_map(WITH_PAGES pixels,meta,q+int2(1,0),rect,flags,srgb);
    float4 c=fetch_map(WITH_PAGES pixels,meta,q+int2(0,1),rect,flags,srgb), d=fetch_map(WITH_PAGES pixels,meta,q+1,rect,flags,srgb);
    return BLEND(BLEND(a,b,t.x),BLEND(c,d,t.x),t.y);
}
float4 mapped(PAGES SAMPLE_IMAGE pixels,SAMPLE_IMAGE params,Varying v,int row,int slot,bool srgb) {
    int4 rect=int4(READ(params,int2(16+slot*4,row)));
    if(rect.z==0)return float4(1,1,1,1);
    uint flags=uint(READ(params,int2(18+slot*4,row)).w);
    float2 uv=uv_for(params,v,row,slot);
    float2 size=float2(rect.zw);
    float2 dx=DX(uv)*size, dy=DY(uv)*size;
    // Principal axes of the projected screen pixel in texture space.
    float a=dot(dx,dx), b=dot(dx,dy), c=dot(dy,dy);
    float d=sqrt(max(0.0f,(a-c)*(a-c)+4.0f*b*b));
    float major2=0.5f*(a+c+d);
    int4 meta=int4(READ(params,int2(19+slot*4,row)));
    uint mode=flags/18;
    if(major2<=1.0f||mode<2||max(rect.z,rect.w)==1) {
        bool nearest=major2<=1.0f?(flags/9)%2==1:mode%2==0;
        return mip_sample(WITH_PAGES pixels,rect,meta,uv,0,flags,srgb,nearest);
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
    for(uint tap=0;tap<count;tap++) {
        float2 at=uv+line_step*((float(tap)+0.5f)/float(count)-0.5f);
        float4 v0=mip_sample(WITH_PAGES pixels,rect,meta,at,lo,flags,srgb,mode%2==0);
        if(mode>=4&&float(lo)<last){
            float4 v1=mip_sample(WITH_PAGES pixels,rect,meta,at,lo+1,flags,srgb,mode%2==0);
            v0=BLEND(v0,v1,lod-float(lo));
        }
        sum+=v0;
    }
    return sum/float(count);
}
struct Basis {float3 t,b;};
Basis basis(float3 n,float3 world,float4 tangent,float2 uv) {
    float3 dx=DX(world),dy=DY(world);
    float2 x=DX(uv),y=DY(uv);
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
#define MAT(i) READ(params,int2(i,row))
#define HEADER(i) READ(params,int2(i,0))
#define MAP(i) mapped(WITH_PAGES pixels,params,v,row,i,false)
#define COLOR_MAP(i) mapped(WITH_PAGES pixels,params,v,row,i,true)
#define PRESENT(i) (MAT(16+(i)*4).z>0.0f)
// Estimate near-field horizon occlusion in world units from this view's
// current opaque depth. Empty, off-screen and distant samples never block.
float contact(SAMPLE_IMAGE depth,LightingParams frame,float4x4 projection,float3 world,float3 normal,float2 pixel,float radius){
    if(radius<=0.0f)return 1.0f;
    float2 size=float2(frame.extent.xy);
    float clip_w=TRANSFORM(projection,float4(world,1)).w;
    float focal=length(float3(TRANSFORM(projection,float4(1,0,0,0)).y,
        TRANSFORM(projection,float4(0,1,0,0)).y,TRANSFORM(projection,float4(0,0,1,0)).y));
    float span=min(96.0f,radius*0.5f*size.y*focal/max(clip_w,1e-5f));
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
            float2 ndc=(float2(q)+0.5f)/size*float2(2,-2)+float2(-1,1);
            float4 pos=TRANSFORM(frame.inverse_camera,float4(ndc,unpack_depth(z),1));
            float3 delta=pos.xyz/pos.w-world;
            float dist=length(delta);
            float h=(dot(normal,delta)-0.008f*radius)/max(dist,1e-8f);
            horizon=max(horizon,saturate(h)*(1.0f-saturate(dist/radius)));
        }
        sum+=horizon;
    }
    return saturate(1.0f-sum/8.0f);
}
float4 surface(PAGES Varying v,bool front,float4 info,float3 scale,SAMPLE_IMAGE pixels,SAMPLE_IMAGE params,
               SAMPLE_IMAGE sky,SAMPLE_IMAGE shadows,SAMPLE_IMAGE bg,SAMPLE_IMAGE camera_z,SAMPLE_IMAGE previous_z) {
    if(info.y==1.0f && info.w>0.0f){
        int2 tile=int2(v.position.xy)/(int2(HEADER(15).xy)/2);
        if(any(tile>=2) || tile.x+2*tile.y+1!=int(info.w)){REJECT;}
    }
    int row=int(info.x);
    float4 factors=MAT(1);
    uint flags=uint(factors.w);
    bool back=front==(info.z<0.0f);
    if(back&&(flags&1)==0){REJECT;}
    float4 base=MAT(0)*COLOR_MAP(0)*v.color;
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
        return float4(float3(z&255,(z>>8)&255,z>>16)/255.0f,1);
    }
    LightingParams frame;
    frame.inverse_camera=COLUMNS(HEADER(0),HEADER(1),HEADER(2),HEADER(3));
    frame.shadow=COLUMNS(HEADER(4),HEADER(5),HEADER(6),HEADER(7));
    frame.eye_exposure=HEADER(12);
    frame.direction_bias=HEADER(13);
    frame.intensity=HEADER(14);
    frame.extent=uint4(HEADER(15));
    float2 uv=v.position.xy/float2(frame.extent.xy);
    float4 pos=TRANSFORM(frame.inverse_camera,float4(uv*float2(2,-2)+float2(-1,1),v.position.z,1));
    float3 world=pos.xyz/pos.w;
    float3 eye=normalize(frame.eye_exposure.xyz-world);
    float3 geom=unit_or(v.normal,float3(0,0,1));
    Basis basis0=basis(geom,world,v.tangent,PRESENT(2)?uv_for(params,v,row,2):v.uv01.xy);
    float3 n=PRESENT(2)?perturb(geom,basis0,MAP(2).rgb,MAT(3).x):geom;
    float3 coat_n=PRESENT(9)?perturb(geom,basis(geom,world,v.tangent,uv_for(params,v,row,9)),MAP(9).rgb,MAT(5).z):geom;
    if(back){n=-n;coat_n=-coat_n;}
    bool sg=(flags&8)!=0;
    float4 mr=sg?COLOR_MAP(1):MAP(1);
    float metal=sg?0.0f:factors.x*mr.b;
    float rough=sg?1.0f-(1.0f-factors.y)*mr.a:factors.y*mr.g;
    if(info.y==8.0f)return float4(n*0.5f+0.5f,rough);
    uint debug=frame.extent.w;
    if(debug==1)return float4(encode_color(base.rgb)*alpha,alpha);
    if(debug==2)return float4(n*0.5f+0.5f,1);
    if(debug==3)return float4(rough,rough,rough,1);
    if(debug==4)return float4(metal,metal,metal,1);
    if(debug==5)return float4(v.position.zzz,1);
    if((flags&2)!=0) {
        if(info.y>=3.0f)return float4(base.rgb*alpha,alpha);
        if(info.y==2.0f)return float4(log2(1.0f+base.rgb)/16.0f,1);
        return float4(encode_color(base.rgb)*alpha,alpha);
    }
    float nv=max(dot(n,eye),1e-4f);
    float3 l=frame.direction_bias.xyz;
    float nl=saturate(dot(n,l));
    float ao=1.0f+MAT(3).y*(MAP(3).r-1.0f);
    float4x4 projection=COLUMNS(HEADER(8),HEADER(9),HEADER(10),HEADER(11));
    ao*=contact(camera_z,frame,projection,world,back?-geom:geom,v.position.xy,HEADER(16).x);
    bool prepared=HEADER(16).y>0.0f;
    float env=frame.intensity.w*ao;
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
    s.footprint=max(1e-8f,0.5f*max(length(DX(delta)),length(DY(delta))));
    float er=sqrt(0.5f*(s.ax+s.ay));
    float2 directional=ggx_energy(pixels,nv,er);
    float avg=directional.y;
    float3 favg=s.weight*(s.f0+(1.0f-s.f0)/21.0f);
    float3 fms=favg*favg*avg/max(1.0f-favg*(1.0f-avg),1e-6f);
    s.multiple=fms*(1.0f-directional.x)/max(1.0f-avg,1e-5f);
    float3 ms=s.multiple*((1.0f-ggx_energy(pixels,nl,er).x)*nl/PI_F);
    float shadowing;
    if(HEADER(16).w>0.0f){
        float zeye=dot(HEADER(34),float4(world,1));
        float4 splits=HEADER(33);
        int index=int(zeye>splits.x)+int(zeye>splits.y)+int(zeye>splits.z);
        int i=17+4*index;
        LightingParams split=frame;
        split.shadow=COLUMNS(HEADER(i),HEADER(i+1),HEADER(i+2),HEADER(i+3));
        int2 origin=int2(frame.extent.xy/2)*int2(index%2,index/2);
        split.extent.xy=frame.extent.xy/2;
        shadowing=visibility_region(shadows,split,world,nl,origin);
    }else{
        shadowing=visibility(shadows,frame,world,nl);
    }
    float3 direct=frame.intensity.xyz*shadowing;
    float3 sum=direct*(ggx(s,n,eye,l,nl,nv)+ms);
    if(env>0.0f)sum+=env*sky_light(sky,pixels,s,n,eye,nv,frame.extent.z,er,prepared);
    float retro=MAT(5).w*MAP(17).r;
    if(retro>0.0f){
        float3 rv=reflect(-eye,n);
        float3 reverse_light=direct*(ggx(s,n,rv,l,nl,nv)+ms);
        if(env>0.0f)reverse_light+=env*sky_light(sky,pixels,s,n,rv,nv,frame.extent.z,er,prepared);
        sum=BLEND(sum,reverse_light,retro);
    }
    float3 emitted=MAT(2).rgb*MAT(2).w*COLOR_MAP(4).rgb;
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
        sum+=intensity*extra;
    }
    if(info.y==2.0f)return float4(log2(1.0f+min(sum,65504.0f))/16.0f,1);
    if(info.y>=3.0f)return float4(min(sum,65504.0f)*alpha,alpha);
    return display_color(float4(sum,alpha),frame.eye_exposure.w);
}
