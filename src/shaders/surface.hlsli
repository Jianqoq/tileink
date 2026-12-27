float3 decode_srgb(float3 c) {
    float3 nonlinear = pow((c + 0.055f) / 1.055f, float3(2.4f,2.4f,2.4f));
    return BLEND(c / 12.92f, nonlinear, step(float3(0.04045f,0.04045f,0.04045f), c));
}
#ifndef TI_DECODE_ONLY
float unpack_depth(float4 packed_z) {
    return dot(round(packed_z.rgb*255.0f),float3(1,256,65536)) / 16777215.0f;
}
float3 unit_or(float3 v,float3 fallback) {
    float r=dot(v,v);
    return r>1e-18f ? v/sqrt(r) : fallback;
}
float3 encode_color(float3 c) {
    c=saturate(c);
    return BLEND(c*12.92f,1.055f*pow(c,float3(1,1,1)/2.4f)-0.055f,step(float3(1,1,1)*0.0031308f,c));
}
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
#if !TI_CORE_REPEAT || !defined(TI_PATH_IMAGES)
#ifdef HAS_BLOCKS
// Static texture operands work even on Vulkan devices without non-uniform
// descriptor indexing. Each input uses its native block decoder.
float4 read_page(PAGES int id,int2 q) {
#if TI_CORE_MAPS && defined(TI_PATH_IMAGES)
    // query_material already resolved the block page to a 1-based image.
    return TI_IMAGES[NonUniformResourceIndex(layer-1)].Load(int3(q,0));
#else
    switch(id){
        case 0:return READ(PAGE(0),q);
        case 1:return READ(PAGE(1),q);
        case 2:return READ(PAGE(2),q);
        case 3:return READ(PAGE(3),q);
        case 4:return READ(PAGE(4),q);
        case 5:return READ(PAGE(5),q);
        default:return READ(PAGE(6),q);
    }
#endif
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
#if TI_CORE_MAPS && defined(TI_PATH_IMAGES)
        value=TI_IMAGES[NonUniformResourceIndex(pixels-1)].Load(int3(address,0));
#else
        value=READ(pixels,address);
#endif
    }
    if(srgb)value.rgb=decode_srgb(value.rgb);
    return value;
}
#endif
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
#if TI_CORE_REPEAT
        // Derive each 4x4 block footprint independently. A narrow side
        // must still occupy one texel after the other side keeps shrinking.
        uint2 size=uint2(rect.zw);
        for(uint i=0u;i<level;++i){
            uint2 blocks=(max(1u,size>>i)+3u)>>2u;
            rect.y+=int(blocks.x*blocks.y);
        }
        rect.zw=int2(max(1u,size>>level));
#else
        for(uint i=0;i<level;i++){
            int2 blocks=(rect.zw+meta.xy-1)/meta.xy;
            rect.y+=blocks.x*blocks.y;
            rect.zw=max(rect.zw/2,int2(1,1));
        }
#endif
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
#if TI_CORE_REPEAT && defined(TI_PATH_IMAGES)
    // The core sampler is bilinear within one mip. Compute the address
    // of the entire footprint together, including wrap and page crossings.
    int2 q=int2(floor(pos-0.5f));
    // Test the selected mip itself. Non-power-of-two images can have
    // power-of-two tails. The mask also wraps negative coordinates.
    uint2 period=uint2(rect.zw);
    uint2 taps=uint2(q)&(period-1u);
    if(any((period&(period-1u))!=0u))
        taps=uint2(wrap_coord(q.x,rect.z,1u),wrap_coord(q.y,rect.w,1u));
    uint x=taps.x,y=taps.y;
    uint2 adj=uint2(x+1u==uint(rect.z)?0u:x+1u,y+1u==uint(rect.w)?0u:y+1u);
    uint4 xx=uint4(x,adj.x,x,adj.x),yy=uint4(y,y,adj.y,adj.y);
    float2 w=pos-0.5f-float2(q);
    // The directory supplies a linear base and power-of-two page pitch
    // in 4x4 blocks for compressed maps or 1x1 blocks for RGBA maps.
    uint shift=rect.x>=16384?2u:0u;
    uint mask=(1u<<shift)-1u;
    uint4 i=uint(rect.y)+(yy>>shift)*((uint(rect.z)+mask)>>shift)+(xx>>shift);
    xx=((i&(uint(meta.z)-1u))<<shift)+(xx&mask);
    yy=((i>>firstbithigh(uint(meta.z)))<<shift)+(yy&mask);
    float4 t[4];
    [unroll]for(uint k=0;k<4;k++)t[k]=TI_IMAGES[NonUniformResourceIndex(layer-1)].Load(int3(xx[k],yy[k],0));
    // Keep all taps in the same FP evaluation order. DXC can fold the
    // divisions in later unrolled iterations into reciprocal multiplies.
    if(srgb){
        t[0].rgb=decode_srgb(t[0].rgb);
        t[1].rgb=decode_srgb(t[1].rgb);
        t[2].rgb=decode_srgb(t[2].rgb);
        t[3].rgb=decode_srgb(t[3].rgb);
    }
    float4 value=BLEND(BLEND(t[0],t[1],w.x),BLEND(t[2],t[3],w.x),w.y);
    if(rect.x>=16384 && (rect.x&8)!=0)value.a=1.0f;
    return value;
#else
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
#endif
}
float4 mapped(PAGES SAMPLE_IMAGE pixels,SAMPLE_IMAGE params,Varying v,int row,int slot,bool srgb) {
#if TI_CORE_REPEAT && defined(TI_PATH_IMAGES)
    // Fixed palettes put base, surface, normal and emission in the
    // otherwise unused graph area. Keep the full atlas offsets.
    uint channel=min(3,slot);
    uint4 entry=asuint(READ(params,int2(96u+channel,row)));
    if(entry.z==0u)return 1.0f;
    int4 rect=int4(entry.x&65535u,entry.y,entry.z&65535u,entry.z>>16u);
    uint flags=entry.x>>16u;
#else
    int4 rect=int4(READ(params,int2(16+slot*4,row)));
    if(rect.z==0)return float4(1,1,1,1);
    uint flags=uint(READ(params,int2(18+slot*4,row)).w);
#endif
#ifdef TI_MATERIAL
    pixels=flags>>8;
    layer=pixels;
    flags&=255u;
#endif
#if TI_CORE_REPEAT
    float2 uv=v.uv01.xy;
#else
    float2 uv=uv_for(params,v,row,slot);
#endif
#if TI_CORE_REPEAT && defined(TI_PATH_IMAGES)
    int4 meta=int4(4,4,entry.w&65535u,entry.w>>16u);
#else
    int4 meta=int4(READ(params,int2(19+slot*4,row)));
#endif
#if TI_POINT_MAPS
    return mip_sample(WITH_PAGES pixels,rect,meta,uv,flags,srgb,true);
#elif TI_LINEAR_MAPS
    // A linear-only palette can also use the fixed directory. Keep the
    // page pitch paired with its linear offset even when no mip is read.
    return mip_sample(WITH_PAGES pixels,rect,meta,uv,flags,srgb,false);
#else
#if TI_CORE_MAPS
    // Resolve the rectangle first. The compact palette admits only
    // bilinear or nearest-level bilinear. Share one set of four taps.
    if(slot!=4 && flags/18==3){
#endif
    float2 size=float2(rect.zw);
#if TI_CORE_REPEAT
    float2 dx=v.dx01.xy*size, dy=v.dy01.xy*size;
#elif defined(TI_MATERIAL)
    float4 shift=READ(params,int2(17+slot*4,row)),cfg=READ(params,int2(18+slot*4,row));
    float2 dx=tex_derivative(v.dx01,v.dx23,shift,cfg)*size;
    float2 dy=tex_derivative(v.dy01,v.dy23,shift,cfg)*size;
#else
    float2 dx=DX(uv)*size, dy=DY(uv)*size;
#endif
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
#if TI_CORE_MAPS
        if(major2>1.0f && max(rect.z,rect.w)>1){
#if TI_CORE_REPEAT && defined(TI_PATH_IMAGES)
            float last=float(meta.w);
#else
            float last=rect.x>=16384?float(meta.w):floor(log2(max(size.x,size.y)));
#endif
            float lod=clamp(log2(sqrt(major2))+READ(params,int2(12,row)).z,0.0f,last);
            uint level=uint(floor(lod+0.5f));
#if TI_CORE_REPEAT && defined(TI_PATH_IMAGES)
            uint4 offsets=asuint(READ(params,int2(100u+channel*4u+(level>>2u),row)));
            rect.y=int(offsets[level&3u]);
            rect.zw=int2(max(1u,uint2(rect.zw)>>level));
#else
            rect=mip_rect(pixels,rect,meta,level,srgb);
#endif
        }
    }
    return mip_sample(WITH_PAGES pixels,rect,meta,uv,flags,srgb,false);
#else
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
    // Bias changes the mip only. Retain the geometric anisotropy and tap offsets.
    lod=clamp(lod+READ(params,int2(12,row)).z,0.0f,last);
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
#endif
#endif
}
struct EvaluatedGraph {float4 base;float metal;float rough;};
EvaluatedGraph eval_graph(SAMPLE_IMAGE params,Varying v,int row,float4 base,float metal,float rough,bool sg,float3 world,float3 n) {
#define MAT(i) READ(params,int2(i,row))
    // Instructions are validated on the host. Register zero means that the
    // corresponding PBR channel retains its original maps and vertex factors.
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
    }
#endif
#undef MAT
    EvaluatedGraph result;
    result.base=base; result.metal=metal; result.rough=rough;
    return result;
}
#ifndef TI_MATERIAL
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
#define MAT(i) READ(params,int2(i,row))
#define HEADER(i) READ(params,int2(i,0))
#define MAP(i) mapped(WITH_PAGES pixels,params,v,row,i,false)
#define COLOR_MAP(i) mapped(WITH_PAGES pixels,params,v,row,i,true)
#define PRESENT(i) (MAT(16+(i)*4).z>0.0f)
float4 surface(PAGES Varying v,bool front,float4 info,float3 scale,SAMPLE_IMAGE pixels,SAMPLE_IMAGE params,
               SAMPLE_IMAGE camera_z,SAMPLE_IMAGE previous_z
               ) {
    int row=int(info.x);
    float4 factors=MAT(1);
    uint flags=uint(factors.w);
    bool back=front==(info.z<0.0f);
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
return float4(float3(z24&255,(z24>>8)&255,z24>>16)/255.0f,1);
        }
        if(info.y==6.0f){
            uint id=uint(info.w);
            return float4(float3(id&255,(id>>8)&255,id>>16)/255.0f,1);
        }
        if(info.y==7.0f)return v.delta/v.clip_w;
    }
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
uint4 extent=uint4(HEADER(15));float2 uv=v.position.xy/float2(extent.xy);
    // Perspective interpolation supplies eye depth without inverting
    // raster Z. The ray basis includes projection jitter.
    float2 ndc=uv*float2(2,-2)+float2(-1,1);
    float3 sight=HEADER(98).xyz*ndc.x+HEADER(99).xyz*ndc.y+HEADER(100).xyz;
float3 world=HEADER(12).xyz+v.clip_w*sight;
    float3 geom=unit_or(v.normal,float3(0,0,1));
    Basis basis0=basis(geom,world,v.tangent,PRESENT(2)?uv_for(params,v,row,2):v.uv01.xy,params,row,PRESENT(2)?2:-1);
    float3 n=PRESENT(2)?perturb(geom,basis0,MAP(2).rgb,MAT(3).x):geom;
    if(back)n=-n;
    bool sg=(flags&8)!=0;
    float4 mr=mapped(WITH_PAGES pixels,params,v,row,1,sg);
    float metal=sg?0.0f:factors.x*mr.b;
    float rough=sg?1.0f-(1.0f-factors.y)*mr.a:factors.y*mr.g;
    EvaluatedGraph resolved=eval_graph(params,v,row,base,metal,rough,sg,world,n);
    base=resolved.base; metal=resolved.metal; rough=resolved.rough;
uint debug=extent.w;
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
// Linear base color is preserved until the final display conversion.
if(info.y>=3.0f)return float4(base.rgb*alpha,alpha);
return float4(encode_color(base.rgb)*alpha,alpha);
}

#endif
#endif
