// Shared RGB24 depth and 8-bit reciprocal residual. The range holds
// 1/near - 1/far and 1/far. Alpha zero is empty and must be tested first.
float camera_depth(float4 d,float2 range_z){
    // Subtract in fixed point. Fast float reassociation can otherwise add
    // the fractional correction to 0xffffff before subtracting the depth.
    int4 bytes=int4(round(d*255.0f));
    int code=bytes.x+(bytes.y<<8)+(bytes.z<<16);
    int eighths=(16777215-code)*8+bytes.w-128;
    return 1.0f/(float(eighths)*(range_z.x/134217720.0f)+range_z.y);
}
float depth_error(float4 d,float z,float2 range_z){
    // Two residual steps cover rounding and interpolation across a primitive.
    // Saturation loses the fractional correction and needs the whole range.
    float units=(d.a<=0.004f||d.a>=1.0f)?16.0f:0.25f;
    return z*z*range_z.x*(units/16777215.0f);
}
