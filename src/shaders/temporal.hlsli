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
float4 temporal_sample(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE old,IMAGE old_z,
                       IMAGE ids,IMAGE old_ids,MOTION_TABLE table,IMAGE pose_delta){
    int2 dims=int2(cfg.extent.xy);
    float4 c=FETCH(img,p);
    if(cfg.extent.w==0) return c;
    float4 tag=FETCH(ids,p);
    if(tag.a==0.0f && tag.r>0.0f) return c;
    // Stationary subpixel wires can vanish from the whole 3x3 footprint
    // during jitter. Neighbourhood clipping and object rejection would erase
    // valid fractional coverage. Every sample here addresses the same pixel.
    float2 ndc=(float2(p)+0.5f)/float2(dims)*float2(2,-2)+float2(-1,1);
    float4 z=FETCH(depth,p);
    if(cfg.jitter.w>=0.0f && dot(cfg.stable,float4(ndc,z.a>0.0f?decode_depth(z):1.0f,1.0f))>=0.0f){
        float4 last=FETCH(old_ids,p);
        if(last.a==0.0f && last.r>0.0f)return c;
        return MIX(FETCH(old,p),c,cfg.jitter.w);
    }
    float4 low=c,high=c,mean=float4(0,0,0,0),square=mean;
    // A history rejection must not display the displaced raster sample.
    // Integrate the current footprint at p + jitter, where the unjittered
    // pixel center lands in this frame. The three box-overlap weights on
    // each axis sum to one and have first moment equal to the jitter.
    float4 resolved=float4(0,0,0,0);
    float2 across=float2(0,0);
    int2 q=p;
    // A thin foreground can lie over a *covered* background. Classify
    // coverage by ownership, not just by whether the depth buffer is clear.
    int same=0;
    bool sky=false;
    // On a silhouette the foreground determines how the coverage moves.
    // Track the other layer too, so a change of sample ownership does not
    // look like a disocclusion when the same edge is present in both frames.
    float4 other=tag;
    bool junction=false;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 r=clamp(p+int2(x,y),int2(0,0),dims-1);
        float4 v=FETCH(img,r);
        low=min(low,v);high=max(high,v);mean+=v;square+=v*v;
        float2 w=0.5f-0.25f*abs(float2(x,y))+0.5f*float2(x,y)*cfg.jitter.xy;
        resolved+=v*(w.x*w.y);
        float4 neighbor=FETCH(ids,r);
        if(cfg.extent.z!=0u)same+=int(all(neighbor==tag));
        sky=sky||(neighbor.a==0.0f && neighbor.r==0.0f);
        if(any(neighbor!=tag)){
            across+=float2(x,y);
            if(any(other!=tag)&&any(other!=neighbor))junction=true;
            other=neighbor;
            float4 d=FETCH(depth,r);
            if(neighbor.a>0.0f&&d.a>0.0f&&(z.a==0.0f||decode_depth(d)<decode_depth(z))){q=r;z=d;}
        }
    }
    float4 key=FETCH(ids,q);
    bool borrowed=any(key!=tag);
    if(borrowed){
        if(tag.a>0.0f&&PREVIOUS_SLOT(table,object_slot(tag))==0u)return c;
        other=tag;
    }
    if(z.a==0.0f||key.a==0.0f) return c;
    uint slot=object_slot(key);
    uint prior=PREVIOUS_SLOT(table,slot);
    if(prior==0) return c;
    // Along an axis-aligned step, bilinear reconstruction already has the
    // required support. A wider kernel would bleed into the revealed wall.
    bool boundary=any(across!=float2(0,0));
    if(boundary)c=all(across!=float2(0,0))?resolved:linear_sample(img,float2(p)+cfg.jitter.xy,dims);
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
    // Fast motion or a junction breaks the two-layer assumption. A
    // background pixel must then show its newly revealed color immediately.
    if(tag.a>0.0f&&any(key!=tag)&&(junction||speed>=1.5f))return c;
    uint alternate=0u;
    if(boundary&&!junction&&speed<1.5f&&other.a>0.0f)alternate=PREVIOUS_SLOT(table,object_slot(other));
    if(prior_tag.a>0.0f && object_slot(prior_tag)!=prior && object_slot(prior_tag)!=alternate) return c;
    // Reproject coverage as well as color. A subpixel silhouette can have
    // an empty tap on either frame. Renormalizing only the covered taps
    // turns that fractional coverage back into a binary edge.
    float4 history=float4(0,0,0,0);
    float total=0.0f;
    int2 base=int2(floor(center));
    float2 f=center-float2(base);
    for(int j=0;j<2;j++)for(int i=0;i<2;i++){
        int2 at=min(base+int2(i,j),dims-1);
        float w=(i==0?1.0f-f.x:f.x)*(j==0?1.0f-f.y:f.y);
        if(w<=0.0f)continue;
        float4 id=FETCH(old_ids,at);
        if(id.a==0.0f){
            if(id.r>0.0f || !sky)continue;
        }else if(object_slot(id)!=alternate||alternate==prior){
            if(object_slot(id)!=prior)continue;
            float d=decode_depth(FETCH(old_z,at));
            if(abs(d-prev.z)>max(0.00002f,(1.0f-prev.z)*0.05f))continue;
        }
        history+=w*FETCH(old,at);
        total+=w;
    }
    if(total<0.01f)return c;
    mean/=9.0f;
    float4 sigma=sqrt(max(square/9.0f-mean*mean,float4(0,0,0,0)));
    float4 range=sigma*(thin?2.5f:MIX(1.5f,0.85f,saturate(speed*0.25f)));
    low=max(low,min(c,mean-range));
    high=min(high,max(c,mean+range));
    // Clip along the color vector. Channel-wise clipping can turn a
    // saturated moving highlight into a differently colored fringe.
    history/=total;
    float3 pivot=0.5f*(low.rgb+high.rgb);
    float3 radius=max(0.5f*(high.rgb-low.rgb),float3(1.e-5f,1.e-5f,1.e-5f));
    float3 ray=history.rgb-pivot;
    float3 t=abs(ray)/radius;
    history.rgb=pivot+ray/max(1.0f,max(t.x,max(t.y,t.z)));
    history=clamp(history,low,high);
    history.rgb=min(history.rgb,float3(history.a,history.a,history.a));
    float response=1.0f/(1.0f+float(cfg.extent.w));
    // A pixel straddling two surfaces carries just one velocity. Limit
    // persistence there so stale fractional coverage cannot trail the edge.
    if(boundary){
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
    if(thin)response=max(response,MIX(0.24f,0.5f,smoothstep(0.4f,1.5f,speed)));
    return MIX(history,c,response);
}
