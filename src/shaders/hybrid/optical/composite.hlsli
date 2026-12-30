// Demodulation must be symmetric about the specular filter. Transmission
// and mirror labels are independent signals and never enter REBLUR.
#if STAGE_prepare_reflections
float3 reconstruct_h(uint2 p,SurfaceH m,float4 original){
    if(FILTERS.y==0||!optical_lobe(m)||m.depth<=0||m.rough<=0||original.w<0)return original.rgb;
    float4 a=asfloat(TI_RAW(35));
    float4 b=asfloat(TI_RAW(36));
    int radius=int(a.x);
    float width=max(b.x,b.y*m.rough);
    float step=max(1.e-6,pixel_width(m.depth)*b.z);
    float3 x=position_h(p).xyz;
    float3 sum=0;
    float weight=0;
    [loop]for(int i=-radius;i<=radius;i++){
        [loop]for(int j=-radius;j<=radius;j++){
            int2 q=int2(p)+int2(i,j);
            if(!inside_view(q))continue;
            float4 data=TI_LOAD(reflected,q);
            if(data.w<=0)continue;
            SurfaceH sample_m=surface_h(q);
            float c=saturate(dot(m.n,sample_m.n));
            if(c<a.y||abs(m.rough-sample_m.rough)>a.z||abs(m.metal-sample_m.metal)>a.w)continue;
            float h=dot(position_h(q).xyz-x,geom_h(p))/step;
            float w=exp(-.5*((i*i+j*j)/(width*width)+h*h))*pow(c,b.w);
            sum+=w*data.rgb/glossy_weight(sample_m);
            weight+=w;
        }
    }
    return weight>0?glossy_weight(m)*(sum/weight):original.rgb;
}
void prepare_reflections(uint2 p){
    SurfaceH m=surface_h(p);
    float4 data=TI_LOAD(reflected,p);
#if EXTERNAL
    guides_h(p,m);
    hy_signal_out[p]=reblur_signal(data.rgb/glossy_weight(m),abs(data.w),m.depth,m.rough);
#else
    dst[p]=float4(reconstruct_h(p,m,data),1);
#endif
}
#endif
#if STAGE_combine_layers
void combine_layers(uint2 p){
    SurfaceH m=surface_h(p);
    float4 raw=TI_LOAD(reflected,p);
    float3 r=raw.rgb;
    if(VIEW_ID!=15u){
#if EXTERNAL
        if(in_nrd_range(m)&&optical_lobe(m)&&raw.w>=0)
            r=unpack_reblur(TI_LOAD(hy_filtered,p))*glossy_weight(m);
#else
        r=TI_LOAD(resolved,p).rgb;
#endif
    }
    float3 t=TI_LOAD(transmitted,p).rgb;
    float3 c=TI_LOAD(base,p).rgb;
    if(VIEW_ID==0u)c+=r+t;
    if(VIEW_ID==14u||VIEW_ID==15u)c=r;
    if(VIEW_ID==16u)c=t;
    dst[p]=float4(sane(c),1);
}
#endif
