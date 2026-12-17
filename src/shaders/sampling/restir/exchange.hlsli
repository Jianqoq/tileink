TiConfig c=settings;
    uint2 size=c.region.xy;
    uint i=p.y*size.x+p.x;
    bool inside=all(p<size);
    bool work=false;
    uint2 q=uint2(0,0);
    TiPool x=ti_zero(),y=ti_zero();
    if(inside){
#if TI_STAGE==2
        x=ti_read_pool(src,p,size.y,c.layout_info.y==0u);
        float4 mv=TI_LOAD(receivers,p+uint2(0,2u*size.y));
        int2 prev=ti_previous(p,size,mv.xy);
        work=all(isfinite(mv.xy))&&ti_gate(c,receivers,previous,p,prev);
        if(!work&&c.features.z!=0u&&any(mv.xy!=mv.zw)&&all(isfinite(mv.zw))){
            prev=ti_previous(p,size,mv.zw);
            work=ti_gate(c,receivers,previous,p,prev);
        }
#ifdef TI_HARDWARE
        // 0: static. 1: geometry changed, replay visibility. 2: the proposal
        // domain moved, so discard old paths even for unchanged receivers.
        uint edits=c.layout_info.z==3u?objects.Load(12):uint(c.layout_info.z==2u);
        if((edits&2u)!=0u)work=false;
#endif
        if(work){
            q=uint2(prev);
            y=ti_pool(old_src,q,size.y);
#ifdef TI_HARDWARE
            // An unchanged receiver can still see a newly occluded segment.
            // Re-evaluate the selected path only across adjacent scene edits.
            if(edits==1u){
                work=y.record.x>0.0f;
                if(work){
#if TI_GEOMETRY_POOL == 1
                    // A one-segment pool has no prefix to replay. Keep the
                    // occlusion query, but eliminate all dynamic path state.
                    TiPath checked_path=ti_finish(c,previous,q,ti_key(y),1u,float4(0,0,0,0),y.endpoint);
#elif TI_GEOMETRY_POOL
                    TiPath checked_path=ti_walk(c,previous,q,ti_key(y),uint(y.sig.z),0u,float4(0,0,0,0),true,y.endpoint);
#else
                    TiPath checked_path=ti_evaluate(c,previous,q,ti_key(y),0u,float4(0,0,0,0));
#endif
                    work=all(checked_path.hit.xyz==y.hit.xyz);
                }
            }
#endif
            float cap=float(c.options.w);
#if TI_EXTRA
            cap+=(1.0f-cap)*pow(TI_LOAD(dup_map,q).x,c.gates.z);
#endif
            y.record.y=min(y.record.y,cap*x.record.y);
            y.color.w=min(16777216.0f,y.color.w+1.0f);
        }
#else
#if TI_EXTRA
        int2 next_coord=ti_neighbor(c,p,i,deltas);
#else
        int2 next_coord=ti_neighbor(c,p,i);
#endif
        work=any(next_coord!=int2(p))&&ti_gate(c,receivers,receivers,p,next_coord);
        if(work){
            q=uint2(next_coord);
#if TI_EXTRA
            if(q.y*size.x+q.x<i){work=false;inside=false;}
#endif
            if(work)y=ti_pool(src,q,size.y);
        }
        // A reciprocal pair has one owner. Other lanes still participate
        // in compact replay barriers, but need no reservoir loads.
        if(inside)x=ti_pool(src,p,size.y);
#endif
    }
#if defined(TI_GEOMETRY_EVAL) && TI_STAGE==2
    // The geometry-only evaluator depends on position, source face, and
    // replay key. ti_gate matched both face IDs and the edit gate already
    // rejected changed endpoints and revalidated moving occluders.
    bool same_receiver=work && all(TI_LOAD(receivers,p+uint2(0,3u*size.y))==
                                   TI_LOAD(previous,q+uint2(0,3u*size.y)));
#endif
    TiShift a,b;
    // TI_FORWARD
    // TI_REVERSE_SHIFT
    if(work){
#if TI_STAGE==2
        x=ti_pair(c,a,b,ti_coin(c,p,10u,0u));
#else
        x=ti_pair(c,a,b,ti_coin(c,p,9u,0u));
#if TI_EXTRA
        y=ti_pair(c,b,a,ti_coin(c,q,9u,0u));
        TI_WRITE(q,y);
#endif
#endif
    }
    if(inside){TI_WRITE(p,x);}
}
