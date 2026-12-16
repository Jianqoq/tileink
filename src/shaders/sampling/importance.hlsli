// Both densities must be evaluated at the same point and in the same measure.
float ti_mis(float2 pdf,uint2 counts,bool power){
    // Disabled techniques must not affect normalization.
    pdf=float2(counts.x==0u?0.0f:pdf.x,counts.y==0u?0.0f:pdf.y);
    float scale=max(pdf.x,pdf.y);
    if(scale<=0.0f)return 0.0f;
    float2 mass=(pdf/scale)*float2(counts);
    if(power)mass*=mass;
    return mass.x>0.0f?mass.x/(mass.x+mass.y):0.0f;
}
float ti_roulette(float p,float u){return u<p?1.0f/p:0.0f;}
// Zero marks a grazing or invalid primary projection.
float ti_primary_footprint(float distance2,float view_cosine){
    float area=12.56637061435917f*distance2/view_cosine;
    return view_cosine>0.0f&&view_cosine<=1.0f&&area>=1.17549435e-38f&&isfinite(area)?area:0.0f;
}
float ti_solid_angle(float p,float distance2,float abs_cos){
    return abs_cos>0.0f?p*distance2/abs_cos:0.0f;
}
