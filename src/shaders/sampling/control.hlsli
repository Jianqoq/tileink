if(any(p!=uint2(0,0)))return;
    float4 state=TI_LOAD(prior,p);
    float2 bounds=float2(settings.options.xy);
    if(settings.options.w==0u)state=float4(float(settings.options.z),0,0,0);
    state.x=clamp(state.x,bounds.x,bounds.y);
    float ms=settings.rules.x;
    if(ms>0.0f){
        state.y=state.y>0.0f?state.y*0.8f+0.2f*ms:ms;
        float error=settings.rules.y/state.y-1.0f;
        if(abs(error)<0.05f)state.z=0.0f;
        else{
            float desired=clamp(state.x*(1.0f+clamp(error*0.5f,-0.25f,0.25f))+state.z,bounds.x,bounds.y);
            state.x=floor(desired+0.5f);
            state.z=desired-state.x;
        }
    }
    TI_STORE(p,state);
}
