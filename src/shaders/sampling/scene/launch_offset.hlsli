#if TI_PREFIX==4 || TI_SOLID_LAUNCH_BOUND
static const float ti_launch_error=2.38418579e-7f;
#endif
#if TI_SOLID_LAUNCH_BOUND
bool ti_solid_launch_interior(float3 position,float3 w,float3 e,float3 f,float3 plane){
    // The smallest barycentric weight times the shortest altitude bounds all
    // three edge clearances from below. Cauchy bounds the longest edge.
    float weight=min(w.x,min(w.y,w.z));
    float side_sq=2.0f*(dot(e,e)+dot(f,f));
    float radius_sq=dot(position,position)*(ti_launch_error*ti_launch_error);
    float clearance_sq=(weight*weight)*dot(plane,plane);
    float scaled_radius_sq=radius_sq*side_sq;
    // A strict factor of four provides a rounding margin. Subnormal or
    // nonfinite bounds go back to the original edge test.
    const float min_normal=1.17549435e-38f;
    return weight>=9.313225746154785e-10f && side_sq>=min_normal &&
        radius_sq>=min_normal && scaled_radius_sq>=min_normal && isfinite(clearance_sq) &&
        clearance_sq>4.0f*scaled_radius_sq;
}
#endif
