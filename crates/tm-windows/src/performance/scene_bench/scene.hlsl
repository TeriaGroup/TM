// TM 3D v1. Fixed 64 x 64 field of rotating cubes on a spring lattice.
Texture2D<float4> poses : register(t0);
Texture2D<float4> material : register(t1);
SamplerState linearWrap : register(s0);

struct Vertex {
    float4 pos : SV_Position;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
    float3 world : TEXCOORD1;
};

static const float3 normals[6] = {
    float3(1,0,0), float3(-1,0,0), float3(0,1,0),
    float3(0,-1,0), float3(0,0,1), float3(0,0,-1)
};
static const float2 corners[6] = {
    float2(-1,-1),float2(-1,1),float2(1,1),
    float2(-1,-1),float2(1,1),float2(1,-1)
};
float3 rotate(float3 p, float s, float c) {
    float3 q = float3(c*p.x + s*p.z, p.y, c*p.z - s*p.x);
    return float3(q.x, 0.94*q.y - 0.342*q.z, 0.342*q.y + 0.94*q.z);
}
Vertex vs_main(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    uint2 tile = uint2(instance % 64, instance / 64);
    float4 pose = poses.Load(int3(tile,0));
    float3 n = normals[vertex / 6];
    float3 u = abs(n.y) > 0.5 ? float3(1,0,0) : normalize(cross(float3(0,1,0),n));
    float3 v = cross(n,u);
    float2 corner = corners[vertex % 6];
    float s,c;
    sincos(pose.w,s,c);
    float3 p = pose.xyz + 0.022 * rotate(n + corner.x*u + corner.y*v,s,c);
    Vertex o;
    o.pos = float4(1.08*p.x,1.92*p.y,p.z-0.2,p.z);
    o.normal = rotate(n,s,c);
    o.world = p;
    o.uv = (tile + 0.5 + 0.49*corner) / 64.0;
    return o;
}
float4 ps_main(Vertex v) : SV_Target {
    float4 surface = material.Sample(linearWrap,v.uv);
    float4 detail = material.Sample(linearWrap,v.uv*3.07);
    float3 n = normalize(v.normal + 0.24*(detail.rgb-0.5));
    float3 view = normalize(-v.world);
    float nDotV = max(0.001,saturate(dot(n,view)));
    float roughness = 0.15 + 0.8*detail.a;
    float a2 = pow(roughness,4);
    float k = (roughness+1)*(roughness+1)/8;
    float3 f0 = lerp(float3(0.04,0.04,0.04),surface.rgb,surface.a);
    float3 color = 0.04*surface.rgb;
    // A 4 x 4 light rig. Evaluate GGX distribution, visibility and Fresnel per light.
    [unroll] for (uint i=0; i<16; ++i) {
        float3 delta = float3((int(i%4)-1.5)*1.1,(int(i/4)-1.5)*0.65,1.15) - v.world;
        float distance2 = dot(delta,delta);
        float3 light = delta*rsqrt(distance2);
        float3 h = normalize(view+light);
        float nDotL = saturate(dot(n,light));
        float nDotH = saturate(dot(n,h));
        float denom = nDotH*nDotH*(a2-1)+1;
        float d = a2/max(0.0001,3.14159*denom*denom);
        float visibility = 0.25/(lerp(nDotV,1,k)*lerp(nDotL,1,k));
        float3 f = f0+(1-f0)*pow(1-saturate(dot(view,h)),5);
        color += (surface.rgb*(1-surface.a)*(1-f)/3.14159 + d*visibility*f)
              * nDotL/(0.5+distance2);
    }
    return float4(color/(1+color),1);
}
