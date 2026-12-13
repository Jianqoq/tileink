// Transform each covered sample back through the same object's previous pose.
// Motion is in pixels, from the current unjittered image to the previous one.
// Compute it at consumption time, avoiding velocity quantization and a write pass.
float decode_depth(float4 z){
    return dot(z.rgb,float3(255.0f,65280.0f,16711680.0f))/16777215.0f;
}
uint object_slot(float4 v) {
    uint3 rgb=uint3(round(v.rgb*255.0f));
    return rgb.x+256*rgb.y+65536*rgb.z;
}
float4 temporal_sample(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE old,IMAGE old_z,
                       IMAGE ids,IMAGE old_ids,MOTION_TABLE table,IMAGE pose_delta){
    int2 dims=int2(cfg.extent.xy);
    float4 c=FETCH(img,p);
    if(cfg.extent.w==0) return c;
    float4 tag=FETCH(ids,p);
    if(tag.a==0.0f && tag.r>0.0f) return c;
    float4 low=c,high=c,mean=float4(0,0,0,0),square=mean;
    float4 z=FETCH(depth,p);
    int2 q=p;
    // Only dilate into the uncovered side of a silhouette. Never borrow
    // another visible object's velocity for an already covered center.
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 r=clamp(p+int2(x,y),int2(0,0),dims-1);
        float4 v=FETCH(img,r);
        low=min(low,v);high=max(high,v);mean+=v;square+=v*v;
        if(tag.a==0.0f) {
            float4 d=FETCH(depth,r);
            if(d.a>0.0f&&(z.a==0.0f||decode_depth(d)<decode_depth(z))){q=r;z=d;}
        }
    }
    float4 key=FETCH(ids,q);
    if(z.a==0.0f||key.a==0.0f) return c;
    uint slot=object_slot(key);
    uint prior=PREVIOUS_SLOT(table,slot);
    if(prior==0) return c;
    float2 size=float2(dims);
    float2 here=float2(q)+0.5f-cfg.jitter.xy;
    float2 ndc=here/size*float2(2,-2)+float2(-1,1);
    float4 pos=float4(ndc,decode_depth(z),1);
    // Interpolated clip displacement is relative to current w. Undo the
    // jitter on its homogeneous component before applying rigid motion.
    if(cfg.jitter.z>0.0f){
        float4 delta=FETCH(pose_delta,q);
        delta.xy-=cfg.jitter.xy*float2(2,-2)/size*delta.w;
        pos+=delta;
    }
    float4 h=COL(table,slot,0)*pos.x+COL(table,slot,1)*pos.y+COL(table,slot,2)*pos.z+COL(table,slot,3);
    if(h.w<=0.0f||h.z<0.0f||h.z>h.w) return c;
    float3 prev=h.xyz/h.w;
    float2 velocity=(prev.xy*float2(0.5f,-0.5f)+0.5f)*size-here;
    float2 center=float2(p)+velocity;
    if(any(center<0.0f)||any(center>size-1.0f))return c;
    float speed=length(velocity);
    float4 prior_tag=FETCH(old_ids,int2(floor(center+0.5f)));
    if(prior_tag.a==0.0f && prior_tag.r>0.0f)return c;
    if(prior_tag.a>0.0f && object_slot(prior_tag)!=prior) return c;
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
            if(id.r>0.0f)continue;
        }else{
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
    float4 range=sigma*MIX(1.5f,0.85f,saturate(speed*0.25f));
    low=max(low,min(c,mean-range));
    high=min(high,max(c,mean+range));
    history=clamp(history/total,low,high);
    history.rgb=min(history.rgb,float3(history.a,history.a,history.a));
    float response=1.0f/(1.0f+float(cfg.extent.w));
    float change=abs(luma(history)-luma(c));
    response=max(response,saturate(speed*0.08f)*(0.32f+0.6f*change));
    return MIX(history,c,response);
}
