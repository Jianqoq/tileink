// Include after reuse.hlsli. Each source is evaluated at the SAME point.
// Accumulate the balance denominator in log space so tiny products retain support.
float ti_log_mass(float confidence,float target,float inverse_j){
    if(min(confidence,min(target,inverse_j))<=0.0f)return -3.40282346e38f;
    return log2(confidence)+log2(target)+log2(inverse_j);
}
float ti_add_mass(float a,float b){
    float m=max(a,b);
    return m<-1e30f?m:m+log2(1.0f+exp2(min(a,b)-m));
}
float ti_balance(float log_mass,float log_total){
    return log_mass<-1e30f?0.0f:exp2(min(log_mass-log_total,0.0f));
}
// Return the canonical and donor parts of a pair, excluding defensive mass.
// Initialize the canonical accumulator to defense before summing these.
float2 ti_partition(float base_log,float donor_log,float share,float defense){
    float m=ti_balance(donor_log,ti_add_mass(base_log,donor_log));
    return (1.0f-defense)*share*float2(1.0f-m,m);
}
TiReservoir ti_gris_offer(TiReservoir r,uint key,float target,float ucw,float jacobian,float mis,float u){
    return ti_add(r,key,target,mis*target*ucw*jacobian,1u,u);
}
float ti_gris_weight(TiReservoir r){return r.target>0.0f?r.sum/r.target:0.0f;}
