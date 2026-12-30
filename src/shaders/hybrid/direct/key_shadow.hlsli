// H33. The key owns its visibility and penumbra. Reservoirs never store it.
struct KeyShadow {
    float3 illumination;
    float visibility;
    float blocker;
    float penumbra;
    bool filterable;
};
KeyShadow directional_shadow(Patch s,uint2 p){
    KeyShadow result=(KeyShadow)0;
    result.visibility=1;
    if(KEY_COLOR.w==0)return result;

    Incident light=key_connection(s,sample_square(p,1u,FRAME_NO));
    result.illumination=sum_incident(s,light);
    bool front=dot(s.m.n,light.dir)>0;
    if(!front&&!any(result.illumination>0)){
        result.visibility=0;
        return result;
    }

    ShadowSegment ray;
    float3 visibility=visibility_rgb(s,light,ray);
    result.visibility=max(visibility.x,max(visibility.y,visibility.z));
    if(result.visibility>0)result.illumination*=visibility/result.visibility;
    // A back-facing sample has zero penumbra. Raw colored transmission
    // retains its visibility as it cannot be represented by SIGMA_SHADOW.
    result.filterable=front&&KEY_AXIS.w>0&&(all(visibility==0)||all(visibility==1));
    if(result.visibility<1&&(result.filterable||VIEW_ID==8u)){
        result.blocker=blocker_distance(s,ray,0);
    }
    if(result.filterable){
        result.penumbra=result.visibility>0?65504.:
            min(.5*result.blocker*tan(KEY_AXIS.w),32768.);
    }
    return result;
}
