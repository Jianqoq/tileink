
// Reconstruct the demodulated signal, then evaluate the receiver once.
// Each direct visibility belongs to a single light. GTAO is an independent
// diagnostic for the raster surface and is not a second visibility term.
float3 direct_h(uint2 p,SurfaceH m){
    float3 direct=TI_LOAD(di,p).rgb;
    if(VIEW_ID==10u)return direct;
#if EXTERNAL
    if(in_nrd_range(m)){
        float4 filtered=TI_LOAD(hy_filtered,p);
        return FILTERS.z==DIFFUSE_REBLUR?unpack_reblur(filtered):sane(filtered.rgb);
    }
#endif
    if(FILTERS.z!=DIFFUSE_SPATIAL||m.depth<=0)return direct;
    float4 f=asfloat(TI_RAW(33));
    int radius=int(f.x);
    float3 position=position_h(p).xyz;
    float sum=1;
    float scale=max(1.e-8,pixel_width(m.depth)*f.z);
    [loop]for(int j=-radius;j<=radius;j++){
        [loop]for(int i=-radius;i<=radius;i++){
            int2 at=int2(i,j);
            int2 q=int2(p)+at;
            if(all(at==0)||!inside_view(q))continue;
            float4 v=tag_h(q);
            if(v.w<=0||dot(v.xyz,m.n)<f.y)continue;
            float h=abs(dot(position_h(q).xyz-position,geom_h(p)))/scale;
            if(h>1)continue;
            float w=exp(-dot(float2(at),float2(at))*f.w)*(1-h);
            direct+=w*TI_LOAD(di,q).rgb;
            sum+=w;
        }
    }
    return direct/sum;
}
float filtered_ao(uint2 p,SurfaceH m){
    float4 f=asfloat(TI_RAW(34));
    if(m.depth<=0||f.x==0||OCC.x<=0)return TI_LOAD(visibility,p).x;
    float3 x=position_h(p).xyz;
    float sum=0,total=0;
    int r=int(f.x);
    [loop]for(int y=-r;y<=r;y++){
        [loop]for(int xx=-r;xx<=r;xx++){
            int2 q=int2(p)+int2(xx,y);
            if(!inside_view(q))continue;
            float4 n=tag_h(q);
            if(n.w<=0||dot(m.n,n.xyz)<f.y)continue;
            float dist=abs(dot(geom_h(p),position_h(q).xyz-x));
            if(dist>pixel_width(m.depth)*f.z)continue;
            float w=exp(-f.w*(xx*xx+y*y));
            sum+=TI_LOAD(visibility,q).x*w;
            total+=w;
        }
    }
    return total>0?sum/total:1;
}
void shade_base(uint2 p){
    SurfaceH m=surface_h(p);
    float4 occ=TI_LOAD(visibility,p);
    float3 lit=0;
    float3 gi=0;
    float3 c=0;
    if(m.depth>0){
        float3 rho=diffuse_h(m,toward_eye(position_h(p).xyz));
        float3 sunlit=TI_LOAD(sun,p).rgb*occ.z;
        lit=rho*direct_h(p,m)+TI_LOAD(glints,p).rgb+sunlit;
#if INDIRECT
        gi=rho*TI_LOAD(bounce,p).xyz;
#endif
#if CAUSTIC_IMAGE
        gi+=rho*asfloat(photon_grid.Load3(12u*pixel_index(p)));
#endif
    }
    switch(VIEW_ID){
        case 1:c=m.depth;break;
        case 2:c=m.depth>0?.5+.5*m.n:0;break;
        case 3:c=m.albedo;break;
        case 4:c=m.rough;break;
        case 5:c=float3(motion_h(p),0);break;
        case 6:c=m.emit;break;
        case 7:c=occ.z;break;
        case 8:c=TI_LOAD(sun,p+uint2(0,SIZE.y)).x;break;
        case 9:c=lit;break;
        case 10:c=TI_LOAD(di,p).xyz;break;
        case 11:c=gi;break;
        case 12:c=filtered_ao(p,m);break;
        case 13:c=occ.y;break;
        case 14:case 15:case 16:c=0;break;
        case 17:c=float3(m.metal,m.glass,m.back);break;
        default:c=m.emit+lit+gi;break;
    }
    dst[p]=float4(c,1);
}
