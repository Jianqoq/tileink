// IDs identify a draw, not a connected surface. Compare reciprocal depths
// relative to the nearer layer, allowing for 24-bit raster quantization.
bool same_layer(float z,float other){
    return abs(z-other)<=max(4.0f/16777215.0f,(1.0f-min(z,other))*0.025f);
}
// A ribbon has two ends on the same depth layer with open space to both
// sides. A step edge or a newly revealed wall fails the second condition.
// Use this test only near discontinuities; a flat interior needs no extra taps.
bool line_tap(int2 at,int2 dims,IMAGE depth,float center){
    float4 z=FETCH(depth,clamp(at,int2(0,0),dims-1));
    return z.a>0.0f && abs(decode_depth(z)-center)<=max(0.00002f,(1.0f-center)*0.035f);
}
float4 line_sample(int2 p,int2 q,int2 dims,IMAGE img,IMAGE depth,float center,float2 jitter,float4 fallback){
    for(int i=0;i<4;i++){
        int2 u=i==0?int2(1,0):(i==1?int2(0,1):(i==2?int2(1,1):int2(1,-1)));
        int2 v=int2(-u.y,u.x);
        if(!line_tap(q+u,dims,depth,center)||!line_tap(q-u,dims,depth,center))continue;
        if(line_tap(q+v,dims,depth,center)||line_tap(q-v,dims,depth,center))continue;
        float2 normal=normalize(float2(v));
        float d=dot(float2(p-q)+jitter,normal);
        if(abs(d)>1.0f)return fallback;
        // Reconstruct the narrow strip at the unjittered pixel center.
        // Selecting the background on the same side avoids cross-edge bleed.
        int2 b=clamp(q+(d>0.0f?v:-v),int2(0,0),dims-1);
        return MIX(FETCH(img,b),FETCH(img,q),1.0f-abs(d));
    }
    return fallback;
}
// The ocean is shaded after opaque depth/IDs. Never let the footprint
// of a submerged mesh decide whether open water can accumulate samples.
bool water_visible(float4 plane,float2 ndc,float4 z){
    return dot(plane,float4(ndc,z.a>0.0f?decode_depth(z):1.0f,1.0f))<0.0f;
}
float4 sea_sample(int2 p,Params cfg,IMAGE img,IMAGE old,IMAGE old_z){
    int2 dims=int2(cfg.extent.xy);
    float2 scale=float2(2,-2)/float2(dims);
    float2 ndc=(float2(p)+0.5f)*scale+float2(-1,1);
    float4 clip=cfg.sea_x*ndc.x+cfg.sea_y*ndc.y+cfg.sea_w;
    float4 current=linear_sample(img,float2(p)+cfg.jitter.xy,dims);
    if(clip.w<=0.0f||clip.z<0.0f||clip.z>clip.w)return current;
    float2 center=(clip.xy/clip.w+float2(1,-1))/scale-0.5f;
    if(any(center<0.0f)||any(center>float2(dims)-1.0f))return current;
    int2 base=int2(floor(center));
    float2 f=center-float2(base);
    float4 history=float4(0,0,0,0);
    float total=0.0f;
    for(int j=0;j<2;j++)for(int i=0;i<2;i++){
        int2 at=min(base+int2(i,j),dims-1);
        float2 uv=(float2(at)+0.5f)*scale+float2(-1,1);
        if(!water_visible(cfg.prior_water,uv,FETCH(old_z,at)))continue;
        float w=(i==0?1.0f-f.x:f.x)*(j==0?1.0f-f.y:f.y);
        history+=w*FETCH(old,at);
        total+=w;
    }
    if(total<0.01f)return current;
    // Plane motion does not include waves or moving specular highlights.
    // Limit persistence and clamp reprojected radiance to the local range.
    float4 lo=current,hi=current;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        float4 v=texel(img,p+int2(x,y),dims);
        lo=min(lo,v);hi=max(hi,v);
    }
    history=clamp(history/total,lo,hi);
    float response=max(1.0f/(1.0f+float(cfg.extent.w)),0.3f+0.5f*abs(luma(history)-luma(current)));
    return MIX(current,history,total*(1.0f-response));
}
float4 temporal_sample(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE old,IMAGE old_z,
                       IMAGE ids,IMAGE old_ids,MOTION_TABLE table,IMAGE pose_delta,IMAGE prior_features,FEATURE_REF features,FEATURE_REF reprojection){
    // Every early exit, including cuts, disocclusions and the separate
    // water resolve, drops the lock. Never consult history on frame zero.
    features=float4(0,0,0,0);
    // xy is the unjittered previous position, z is valid history mass,
    // w excludes changing light, unsupported surfaces and water from reuse.
    reprojection=float4(0,0,0,1);
    int2 dims=int2(cfg.extent.xy);
    float4 c=FETCH(img,p);
    if(cfg.extent.w==0) return c;
    float4 tag=FETCH(ids,p);
    // Stationary subpixel wires can vanish from the whole 3x3 footprint
    // during jitter. Neighbourhood clipping and object rejection would erase
    // valid fractional coverage. Every sample here addresses the same pixel.
    float2 ndc=(float2(p)+0.5f)/float2(dims)*float2(2,-2)+float2(-1,1);
    float4 z=FETCH(depth,p);
    if(cfg.jitter.w>=0.0f && dot(cfg.stable,float4(ndc,z.a>0.0f?decode_depth(z):1.0f,1.0f))>=0.0f){
        float4 last=FETCH(old_ids,p);
        if(last.a==0.0f && last.r>0.0f)return c;
        // A negative mask marks a fully converged stationary footprint.
        reprojection=float4(float2(p),1,cfg.jitter.w==0.0f?-1.0f:0.0f);
        return MIX(FETCH(old,p),c,cfg.jitter.w);
    }
    if(water_visible(cfg.water,ndc,z))return sea_sample(p,cfg,img,old,old_z);
    if(tag.a==0.0f && tag.r>0.0f) return c;
    float4 low=c,high=c,mean=float4(0,0,0,0),square=mean;
    // A history rejection must not display the displaced raster sample.
    // Integrate the current footprint at p + jitter, where the unjittered
    // pixel center lands in this frame. The three box-overlap weights on
    // each axis sum to one and have first moment equal to the jitter.
    float4 resolved=float4(0,0,0,0);
    float2 across=float2(0,0);
    int2 q=p;
    float4 cross_luma=float4(0,0,0,0);
    // A thin foreground can lie over a *covered* background. Classify
    // coverage by ownership, not just by whether the depth buffer is clear.
    float4 original=z;
    int same=0;
    bool sky=false;
    // On a silhouette the foreground determines how the coverage moves.
    // Track the other layer too, so a change of sample ownership does not
    // look like a disocclusion when the same edge is present in both frames.
    float4 other=tag;
    int2 second=p;
    float4 behind=z;
    bool junction=false;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 r=clamp(p+int2(x,y),int2(0,0),dims-1);
        float4 v=FETCH(img,r);
        low=min(low,v);high=max(high,v);mean+=v;square+=v*v;
        float2 w=0.5f-0.25f*abs(float2(x,y))+0.5f*float2(x,y)*cfg.jitter.xy;
        resolved+=v*(w.x*w.y);
        if(y==0 && x!=0)cross_luma[x<0?0:1]=luma(v);
        if(x==0 && y!=0)cross_luma[y<0?2:3]=luma(v);
        float4 neighbor=FETCH(ids,r);
        float4 d=FETCH(depth,r);
        bool surface=all(neighbor==tag) && (original.a==0.0f ||
                     (d.a>0.0f && same_layer(decode_depth(original),decode_depth(d))));
        same+=int(surface);
        sky=sky||(neighbor.a==0.0f && neighbor.r==0.0f);
        if(!surface){
            if(any(second!=p) && (any(other!=neighbor) ||
               !same_layer(decode_depth(behind),decode_depth(d))))junction=true;
            across+=float2(x,y);
            other=neighbor;
            second=r;
            behind=d;
            if(neighbor.a>0.0f&&d.a>0.0f&&(z.a==0.0f||decode_depth(d)<decode_depth(z))){q=r;z=d;}
        }
    }
    float4 key=FETCH(ids,q);
    bool borrowed=any(q!=p);
    if(borrowed){
        if(tag.a>0.0f&&PREVIOUS_SLOT(table,object_slot(tag))==0u)return c;
        other=tag;
        second=p;
        behind=FETCH(depth,p);
    }
    if(z.a==0.0f||key.a==0.0f) return c;
    uint slot=object_slot(key);
    uint prior=PREVIOUS_SLOT(table,slot);
    if(prior==0) return c;
    // Use the narrower footprint on a single axis-aligned transition.
    // Intersections need two-dimensional support even when offsets cancel.
    bool boundary=junction||any(across!=float2(0,0));
    float raw=luma(c);
    float2 a=raw-cross_luma.xz,b=raw-cross_luma.yw;
    float2 peaks=max(min(a,b),min(-a,-b));
    float ridge=smoothstep(0.045f,0.18f,max(peaks.x,peaks.y));
    if(boundary)c=all(across!=float2(0,0))||junction?resolved:linear_sample(img,float2(p)+cfg.jitter.xy,dims);
    float2 size=float2(dims);
    float2 here=float2(q)+0.5f-cfg.jitter.xy;
    float4 delta=cfg.jitter.z>0.0f?FETCH(pose_delta,q):float4(0,0,0,0);
    float4 h=previous_clip(here,size,decode_depth(z),cfg.jitter.xy,delta,table,slot);
    if(h.w<=0.0f||h.z<0.0f||h.z>h.w) return c;
    float3 prev=h.xyz/h.w;
    float2 velocity=(prev.xy*float2(0.5f,-0.5f)+0.5f)*size-here;
    float2 center=float2(p)+velocity;
    if(any(center<0.0f)||any(center>size-1.0f))return c;
    float speed=length(velocity);
    int foreground=borrowed?9-same:same;
    bool thin=cfg.extent.z!=0u && !junction && foreground>0 && foreground<=5 && speed<2.0f;
    if(thin)c=line_sample(p,q,dims,img,depth,decode_depth(z),cfg.jitter.xy,c);
    float4 prior_tag=FETCH(old_ids,int2(floor(center+0.5f)));
    // A clear history tap is valid fractional coverage only at a current
    // silhouette. In the interior it is newly exposed sky and must not
    // brighten a dark texel just because its neighbours are bright.
    if(prior_tag.a==0.0f && (prior_tag.r>0.0f || !sky))return c;
    // A pixel footprint may span either side of an occlusion edge.
    // Require both a matching reprojected layer and subpixel velocity
    // agreement before sharing history between different depth layers.
    uint alternate=0u;
    float peer_z=0.0f;
    bool coherent=false;
    if(boundary&&!junction&&other.a>0.0f&&behind.a>0.0f){
        uint peer=object_slot(other);
        alternate=PREVIOUS_SLOT(table,peer);
        if(alternate!=0u){
            float4 offset=cfg.jitter.z>0.0f?FETCH(pose_delta,second):float4(0,0,0,0);
            float4 alt=previous_clip(here,size,decode_depth(behind),cfg.jitter.xy,offset,table,peer);
            if(alt.w>0.0f){
                float3 projected=alt.xyz/alt.w;
                peer_z=projected.z;
                coherent=all(abs(projected.xy-prev.xy)*size<0.45f)&&peer_z>=0.0f&&peer_z<=1.0f;
            }
        }
        if(!coherent)alternate=0u;
    }
    if(tag.a>0.0f&&borrowed&&!coherent&&speed>=1.5f)return c;
    if(prior_tag.a>0.0f && object_slot(prior_tag)!=prior && object_slot(prior_tag)!=alternate) return c;
    // Reproject coverage as well as color. A subpixel silhouette can have
    // an empty tap on either frame. Renormalizing only the covered taps
    // turns that fractional coverage back into a binary edge.
    float4 history=float4(0,0,0,0);
    float total=0.0f;
    float4 lower=float4(1,1,1,1),upper=float4(0,0,0,0);
    float4 previous=float4(0,0,0,0);
    int2 base=int2(floor(center));
    float2 f=center-float2(base);
    for(int j=0;j<2;j++)for(int i=0;i<2;i++){
        int2 at=min(base+int2(i,j),dims-1);
        float w=(i==0?1.0f-f.x:f.x)*(j==0?1.0f-f.y:f.y);
        if(w<=0.0f)continue;
        float4 id=FETCH(old_ids,at);
        if(id.a==0.0f){
            if(id.r>0.0f || !sky)continue;
        }else{
            uint owner=object_slot(id);
            float d=decode_depth(FETCH(old_z,at));
            bool primary=owner==prior&&same_layer(d,prev.z);
            bool peer=owner==alternate&&coherent&&same_layer(d,peer_z);
            if(!primary&&!peer)continue;
        }
        float4 sample_color=FETCH(old,at);
        lower=min(lower,sample_color);upper=max(upper,sample_color);
        history+=w*sample_color;
        if(cfg.extent.z!=0u)previous+=w*FETCH(prior_features,at);
        total+=w;
    }
    if(total<0.01f)return c;
    previous/=total;
    // Estimate the frequency of foreground coverage along the motion
    // trajectory. A flat step is not a line. Opposite-side contrast also
    // catches thin trim that has no useful geometric depth separation.
    float keep=0.0f;
    if(cfg.extent.z!=0u && !junction && speed<2.0f){
        float valid=smoothstep(0.4f,0.95f,total)*(1.0f-smoothstep(0.7f,2.0f,speed));
        float hit=borrowed?0.0f:1.0f;
        float coverage=MIX(hit,previous.r,previous.a>0.0f?0.8f*valid:0.0f);
        float mixed=4.0f*coverage*(1.0f-coverage);
        float support=max(ridge,thin?max(0.4f,mixed):0.0f);
        // A sign reversal after a valid observation indicates alternating
        // samples. A monotonic illumination change must not renew a lock.
        // Use only current evidence to acquire. A missing feature can
        // coast briefly, never beyond a disocclusion or velocity break.
        float change=raw-previous.g;
        float last=2.0f*previous.b-1.0f;
        float oscillating=previous.a>0.0f && change*last<0.0f ?
            smoothstep(0.02f,0.1f,min(abs(change),abs(last))):0.0f;
        float evidence=max(support*0.5f,oscillating*support);
        float lock=valid*max(evidence,max(0.0f,previous.a-0.18f));
        keep=valid*max(support,lock);
        features=float4(coverage,raw,previous.a>0.0f?0.5f+0.5f*change:0.5f,lock);
    }
    mean/=9.0f;
    float4 sigma=sqrt(max(square/9.0f-mean*mean,float4(0,0,0,0)));
    float4 range=sigma*(thin?2.5f:MIX(1.5f,0.85f,saturate(speed*0.25f)));
    range*=1.0f+0.5f*keep;
    low=max(low,min(c,mean-range));
    high=min(high,max(c,mean+range));
    history/=total;
    // Subpixel translation repeatedly convolves bilinear history with a
    // tent. Cancel its second moment with a bounded cross-shaped stencil
    // only on complete footprints. Clamp the result to the central taps.
    if(total>0.999f&&speed>0.01f){
        int2 anchor=int2(floor(center+0.5f));
        float4 base_color=FETCH(old,anchor);
        float4 x0=texel(old,anchor-int2(1,0),dims),x1=texel(old,anchor+int2(1,0),dims);
        float4 y0=texel(old,anchor-int2(0,1),dims),y1=texel(old,anchor+int2(0,1),dims);
        float2 moment=0.4f*f*(1.0f-f);
        float4 offset=moment.x*(2.0f*base_color-x0-x1)+moment.y*(2.0f*base_color-y0-y1);
        history=clamp(history+offset,lower,upper);
    }
    // The neighbourhood can momentarily lose a subpixel line. Allow a
    // bounded residual only for supported history, never more than 6%.
    float slack=0.06f*features.a;
    low.rgb-=slack;
    high.rgb+=slack;
    // Clip along the color vector. Channel-wise clipping can turn a
    // saturated moving highlight into a differently colored fringe.
    float3 pivot=0.5f*(low.rgb+high.rgb);
    float3 radius=max(0.5f*(high.rgb-low.rgb),float3(1.e-5f,1.e-5f,1.e-5f));
    float3 ray=history.rgb-pivot;
    float3 t=abs(ray)/radius;
    history.rgb=pivot+ray/max(1.0f,max(t.x,max(t.y,t.z)));
    history=clamp(history,low,high);
    history.rgb=clamp(history.rgb,float3(0,0,0),float3(history.a,history.a,history.a));
    float response=1.0f/(1.0f+float(cfg.extent.w));
    // A pixel straddling two surfaces carries just one velocity. Limit
    // persistence there so stale fractional coverage cannot trail the edge.
    if(coherent){
        response=max(response,0.075f);
    }else if(boundary){
        // A near-axis edge produces long runs of identical coverage.
        // Hold valid subpixel history longer there than on a diagonal.
        float rate=all(across!=float2(0,0))?speed:0.5f*speed;
        response=max(response,0.5f*smoothstep(0.1f,0.75f,rate));
    }
    float change=abs(luma(history)-luma(c));
    response=max(response,saturate(speed*0.08f)*(0.32f+0.6f*change));
    // Invalid depth / ownership taps reduce confidence instead of letting
    // one tiny bilinear contribution dominate a full history frame.
    response=max(response,1.0f-total);
    if(thin&&!coherent)response=max(response,MIX(0.24f,0.5f,smoothstep(0.4f,1.5f,speed)));
    float contrast=max(0.0f,luma(high)-luma(low));
    float reactive=smoothstep(0.06f,0.27f,max(0.0f,change-0.55f*contrast));
    reprojection=float4(center,total, max(reactive,junction?0.8f:0.0f));
    return MIX(history,c,MIX(response,min(0.16f,response),keep));
}
