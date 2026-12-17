bool ti_connect(TiConfig c,float4 e,float4 pdf,bool diffuse,float area,bool last,bool nee){
    if(c.options.y==1u||(last&&nee&&c.features.y!=0u))return true;
    if(pdf.z<c.rules.x)return false;
    if(c.features.x==0u)return pdf.w>=c.rules.x&&e.x>=c.rules.y*c.rules.y;
    float size_limit=c.rules.z*area;
    return e.x>=size_limit*pdf.x*e.z&&(last||diffuse||e.x>=size_limit*pdf.y*e.y);
}
