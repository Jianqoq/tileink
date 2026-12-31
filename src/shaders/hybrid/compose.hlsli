float3 hy_reflection(uint2 p,HySurface m){
#if HY_FILTERED
    [branch]if((hy_trace_specular(m)
#ifdef HY_DIRECT_SPECULAR_PLANE
                || hy_filter_direct_specular(m)
#endif
    ) && m.depth<HY_NRD_RANGE) {
        float3 rgb=hy_unpack_reblur(TI_LOAD(hy_filtered,p).rgb);
        if(all(isfinite(rgb)))
            return max(0,rgb)*max(0.025f,m.f0);
    }
#endif
    return TI_LOAD(resolved,p).rgb;
}
void hy_compose(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float4 base=TI_LOAD(base_hdr,p);
    float3 layer=0,reflection=0;
    if(TI_RAW(21u).w!=0) {
#if HY_SEPARATE_TRANSMISSION
        bool separate=m.transmit>0 && hy_rear_candidate(m);
#else
        const bool separate=false;
#endif
        reflection=hy_reflection(p,m);
        if(hy_mirror_demodulation(m)) {
            float2 factor=TI_LOAD(optical,p).zw;
            if(factor.x<0) {
                reflection*=hy_unpack_rgb(factor.y);
            }
        }
        // The sparse optical pass writes the transmission plane only for
        // transmitting pixels. ReflectionSource uses the raw labels instead.
        [branch]if(!separate && m.live>0 && m.transmit>0 && TI_RAW(20u).w>0 &&
                    !(hy_trace_specular(m) && TI_RAW(23u).y==2u && TI_RAW(23u).z!=0u && m.depth<HY_NRD_RANGE))
            layer=TI_LOAD(optical,p).rgb;
        // Restore material boundaries after REBLUR. The sharp transmitted
        // emission has already crossed the pane and must be added only once.
        if(hy_reuse_receiver(m)){
            float2 reflected=TI_LOAD(optical,p).xy;
            if(reflected.x<0)layer+=hy_unpack_rgb(reflected.y)*exp2(-reflected.x-64.f);
        }
#if HY_SEPARATE_TRANSMISSION
        if(separate)layer+=TI_LOAD(hy_transmission,p).rgb;
        else
#endif
        if(hy_reuse_receiver(m) && m.transmit>0 && TI_RAW(20u).w>0) {
            float2 link=TI_LOAD(optical,p).zw;
            if(link.x<=HY_RESPONSE_TAG)reflection*=hy_unpack_rgb(link.y);
            else if(link.x<0)layer+=hy_unpack_rgb(link.y)*exp2(-link.x-64.f);
        }
    }
    float3 color=base.rgb+reflection+layer;
#if TI_POINT_PROGRAM
    if(TI_RAW(0u).z==0u) {
        float3 origin=HY_CAMERA;
        float3 d=TI_LOAD(receivers,hy_plane(p,3u)).xyz-origin;
        float len=length(d);
        if(m.depth<=0) {
            float2 xy=(float2(p)+0.5f)/float2(HY_SIZE)*float2(2,-2)+float2(-1,1);
            float4 z=ti_unproject(float4(xy,1,0));
            d=z.xyz-origin*z.w;len=HY_INF;
        }
        float3 beta=1,inscatter=0;
        ti_program_segment(ti_program_camera(),true,origin,normalize(d),len,p,0,beta,inscatter);
        color=inscatter+color*beta;
    }
#endif
#if HY_COMPOSE_GUIDES
    bool mirror=false;
#if HY_VIRTUAL_GUIDES
    mirror=TI_RAW(40u).w!=0u && hy_mirror_demodulation(m);
#endif
    hy_write_guides(p,m.depth,mirror,color);
#else
    [branch]if(TI_RAW(0u).z==0u){TI_STORE(p,float4(hy_clean(color),1));return;}
    float4 direct=TI_LOAD(sunlight,p);
    float4 key=TI_LOAD(sunlight,hy_plane(p,1));
    float4 local=TI_LOAD(ambient,p);
    float2 velocity=TI_LOAD(receivers,hy_plane(p,2)).xy;
    switch(TI_RAW(0).z) {
        case 1: color=m.depth/max(asfloat(TI_RAW(1).y),1e-6f);break;
        case 2: color=m.depth>0?m.n*0.5f+0.5f:0;break;
        case 3: color=m.color;break;
        case 4: color=m.rough;break;
        case 5: color=all(abs(velocity)<1e6f)?float3(saturate(0.5f+(velocity+asfloat(TI_RAW(1)).zw-asfloat(TI_RAW(22)).xy)/32),0):float3(1,0,1);break;
        case 6: color=m.emission;break;
        case 7: color=direct.w;break;
        case 8: color=key.w<HY_INF?key.w/(1+key.w):0;break;
        case 9: color=base.rgb;break;
        case 10: color=direct.rgb;break;
        case 11: color=base.rgb;break;
        case 12: color=base.a;break;
        case 13: color=local.y;break;
        case 14: color=reflection;break;
        case 15: color=reflection;break;
        case 16: color=layer;break;
        case 17: color=m.depth>0?frac(float3(0.29f,0.47f,0.79f)*(m.row+1)):0;break;
    }
    TI_STORE(p,float4(hy_clean(color),1));
#endif
}
