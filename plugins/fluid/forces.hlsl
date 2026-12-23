// Store the pressure impulse (dt * pressure / density / dx) and RHS.
// The free surface uses zero pressure, banks and the lower band reflect.
float3 forced(int2 i) {
    float3 u=grid0[i].xyz;
    u.xy=lerp(u.xy,current(column(i)).xy,saturate(dt*2));
    u.z-=g*dt;
    return u;
}
