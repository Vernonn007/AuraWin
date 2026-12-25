#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <d3dcompiler.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <vector>
#include <cwchar>

#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "d3dcompiler.lib")

struct alignas(16) Params {
    float dimensions[4]; // width, height, inset, corner radius
    float shape[4];      // thickness, glow, haze, bump amount
    float motion[4];     // reactivity, flow, one-stretch enabled, stretch length
    float timing[4];     // time, flow speed, roundness, beat punch
    float controls[4];   // bass, idle glow, reserved, reserved
    float colors[16];    // four RGBA palette stops
    float spectrum[64];  // 64 audio bands
    float peaks[128];    // up to 32 peak locations and levels
    float peakMeta[4];   // peak count
    float notch[4];      // pill left, top, right, bottom (pixels)
    float notch2[4];     // gap, enabled, corner radius, reserved
    float bassFlash[4];  // colour r,g,b and strength (0 = off)
};

struct Renderer {
    ID3D11Device* device = nullptr;
    ID3D11DeviceContext* context = nullptr;
    ID3D11ComputeShader* shader = nullptr;
    ID3D11Buffer* constants = nullptr;
    ID3D11Texture2D* output = nullptr;
    ID3D11Texture2D* staging = nullptr;
    ID3D11UnorderedAccessView* outputUav = nullptr;
    UINT width = 0, height = 0;
    wchar_t adapterName[128] = L"Direct3D hardware adapter";
    ~Renderer() {
        if (outputUav) outputUav->Release();
        if (staging) staging->Release();
        if (output) output->Release();
        if (constants) constants->Release();
        if (shader) shader->Release();
        if (context) context->Release();
        if (device) device->Release();
    }
};

static char g_lastError[1024]={0};
static const char* shaderSource = R"HLSL(
cbuffer C : register(b0) {
    float4 dimensions;
    float4 shape;
    float4 motion;
    float4 timing;
    float4 controls;
    float4 colors[4];
    float4 spectrum[16];
    float4 peaks[32];
    float4 peakMeta;
    float4 notch;
    float4 notch2;
    float4 bassFlash;
};
RWTexture2D<float4> outputImage : register(u0);
float band(uint i) { float4 v=spectrum[i>>2]; return v[i&3]; }
float audioAt(float f) {
    float p=saturate(f)*63.0; uint i=(uint)p, j=min(i+1,63); float u=p-i;
    float a=band(i==0?0:i-1), b=band(i), c=band(j), d=band(min(j+1,63));
    float v=0.5*((2*b)+(-a+c)*u+(2*a-5*b+4*c-d)*u*u+(-a+3*b-3*c+d)*u*u*u);
    return saturate(v);
}
float4 paletteAt(float t) {
    float p=frac(t-motion.y)*4.0; uint i=(uint)p; float u=smoothstep(0.0,1.0,frac(p));
    return lerp(colors[i],colors[(i+1)&3],u);
}
float wrappedDistance(float t, float c) {
    float d=abs(t-c); return min(d,1.0-d);
}
float bumpLobe(float t, float c, float sigma) {
    float x=saturate(1.0-wrappedDistance(t,c)/max(0.0001,sigma));
    return x*x*(3.0-2.0*x);
}
float roundedRectSdf(float2 p, float2 halfSize, float r) {
    float2 q=abs(p)-halfSize+r;
    return length(max(q,0.0))+min(max(q.x,q.y),0.0)-r;
}
float perimeterAt(float2 b, float w, float h, float r) {
    float top=max(0.0,w-2.0*r), side=max(0.0,h-2.0*r), q=1.57079632679*r;
    float per=2.0*top+2.0*side+4.0*q;
    if (per<1.0) return 0.0;
    float d;
    if (r<0.5) {
        if (b.y<0.5) d=clamp(b.x,0.0,w);
        else if (b.x>w-0.5) d=w+clamp(b.y,0.0,h);
        else if (b.y>h-0.5) d=w+h+clamp(w-b.x,0.0,w);
        else d=2.0*w+h+clamp(h-b.y,0.0,h);
        return frac(d/per);
    }
    if (b.y<r && b.x<=w-r) d=clamp(b.x-r,0.0,top);
    else if (b.x>w-r && b.y<r) {
        float a=atan2(b.y-r,b.x-(w-r)); d=top+(a+1.57079632679)*r;
    } else if (b.x>w-r && b.y<=h-r) d=top+q+clamp(b.y-r,0.0,side);
    else if (b.x>w-r && b.y>h-r) {
        float a=atan2(b.y-(h-r),b.x-(w-r)); d=top+q+side+a*r;
    } else if (b.y>h-r && b.x>=r) d=top+q+side+q+clamp(w-r-b.x,0.0,top);
    else if (b.x<r && b.y>h-r) {
        float a=atan2(b.y-(h-r),b.x-r); d=2.0*top+2.0*q+side+(a-1.57079632679)*r;
    } else if (b.x<r && b.y>=r) d=2.0*top+side+3.0*q+clamp(h-r-b.y,0.0,side);
    else {
        float a=atan2(b.y-r,b.x-r); if (a<0.0) a+=6.28318530718;
        d=2.0*top+2.0*side+3.0*q+(a-3.14159265359)*r;
    }
    return frac(d/per);
}
[numthreads(16,16,1)]
void main(uint3 id:SV_DispatchThreadID) {
    uint w=(uint)dimensions.x,h=(uint)dimensions.y;
    if(id.x>=w||id.y>=h) return;
    float inset=max(0.0,dimensions.z), radius=clamp(dimensions.w,0.0,min(w,h)*0.5-inset);
    float sw=max(1.0,w-2.0*inset), sh=max(1.0,h-2.0*inset);
    float2 local=float2(id.xy)+0.5-float2(inset,inset);
    float2 center=float2(sw,sh)*0.5;
    float2 centered=local-center;
    float sdf=roundedRectSdf(centered,float2(sw,sh)*0.5,radius);
    float2 q=abs(centered)-(float2(sw,sh)*0.5-radius);
    float2 outside=max(q,0.0);
    float2 normal;
    if(any(outside>0.0)) normal=sign(centered)*normalize(outside);
    else normal=(q.x>q.y)?float2(sign(centered.x),0.0):float2(0.0,sign(centered.y));
    float2 boundary=local-normal*sdf;
    float t=perimeterAt(boundary,sw,sh,radius);
    // Around the notch: the light hugs the pill. Inside the pill there is nothing; near it the light's depth is measured
    // from the pill's outline, and the position along the outline follows the pill's x range on the top edge.
    float inwardBase=max(0.0,-sdf);
    if(notch2.y>0.5) {
        float2 g=float2(id.xy)+0.5;
        float2 pc=float2((notch.x+notch.z)*0.5,(notch.y+notch.w)*0.5);
        float2 hs=float2((notch.z-notch.x)*0.5,(notch.w-notch.y)*0.5);
        float prad=min(notch2.z,min(hs.x,hs.y));
        float pillD=roundedRectSdf(g-pc,hs,prad)-notch2.x;
        if(pillD<=0.0) { outputImage[id.xy]=float4(0.0,0.0,0.0,0.0); return; }
        if(pillD<inwardBase) {
            inwardBase=pillD;
            float px=clamp(local.x,notch.x-inset,notch.z-inset);
            t=perimeterAt(float2(clamp(px,0.0,sw),0.0),sw,sh,radius);
        }
    }
    float perimeter=2.0*(sw+sh-4.0*radius)+6.28318530718*radius;
    float top=max(0.0,sw-2.0*radius), side=max(0.0,sh-2.0*radius), quarter=1.57079632679*radius;
    float c0=(top+0.5*quarter)/max(1.0,perimeter);
    float c1=(top+quarter+side+0.5*quarter)/max(1.0,perimeter);
    float c2=(2.0*top+2.0*quarter+side+0.5*quarter)/max(1.0,perimeter);
    float c3=(2.0*top+2.0*side+3.5*quarter)/max(1.0,perimeter);
    float cornerDistance=min(min(wrappedDistance(t,c0),wrappedDistance(t,c1)),
                             min(wrappedDistance(t,c2),wrappedDistance(t,c3)))*perimeter;
    float cornerFactor=smoothstep(0.0,max(40.0,radius+40.0),cornerDistance);
    float cornerGlow=1.0-cornerFactor;
    float bassCenter=(top+quarter+side+quarter+top*0.5)/max(1.0,perimeter);
    float d=abs(frac(t-bassCenter+1.5)-0.5)*2.0;
    float bassEnergy=0.0;
    [unroll] for(uint bi=0;bi<12;bi++) bassEnergy+=band(bi);
    bassEnergy/=12.0;
    float bassNear=1.0-smoothstep(0.015,0.11,d);
    // Keep the low-to-high perimeter map, while giving the top the same
    // upper-mid contribution that already animates the side edges.
    float localNote=max(audioAt(d),audioAt(min(d,0.30))*1.30);
    float energy=max(localNote,bassEnergy*bassNear*(0.45+controls.x*0.65));
    energy=saturate(energy);
    float reactive=clamp(motion.x,0.0,1.43);
    // Keep the outer screen edge anchored. At silence the colored rim is thin,
    // slightly fuller along straight middles and slimmer through the corners.
    // Each audio peak pushes the inner edge inward as a broad liquid bulge.
    float inward=inwardBase;
    float profile=lerp(0.42,1.0,cornerFactor);
    float idleDepth=lerp(6.0,10.0,profile);
    // The thickness slider is the hard ceiling. Peaks drive the colored fill
    // all the way to that ceiling, but no separate bump term can exceed it.
    float thicknessLimit=shape.x*(1.0+0.15*smoothstep(1.5,16.0,shape.x));
    float maxDepth=idleDepth+thicknessLimit*profile;
    // Keep the colored line thin and add localized, rounded protrusions.
    // Their spectrum positions stay anchored; audio notes control their height.
    float vocalActivity=saturate(controls.w*3.8);
    float noteActivity=max(energy,max(controls.z*0.85,vocalActivity*0.60));
    float bumpStrength=saturate(pow(noteActivity,0.62)*(0.65+0.65*reactive)
        *(0.55+0.75*max(0.0,shape.w))+0.10*max(0.0,timing.w)
        +0.18*vocalActivity);
    float bassBurst=smoothstep(0.08,0.45,bassEnergy)*pow(bassEnergy,0.5)
        *(0.60+0.40*max(0.0,controls.x));
    bumpStrength=saturate(bumpStrength+bassBurst*bassNear*0.55);
    float sigma=(0.012+max(0.0,shape.w)*0.006)
        *(0.85+0.15*clamp(timing.z,0.0,1.43));
    float lobes=0.0;
    uint peakCount=min((uint)peakMeta.x,32u);
    [loop] for(uint pi=0;pi<peakCount;pi++) {
        float frequency=peaks[pi].x;
        float peakAmount=smoothstep(0.035,0.28,peaks[pi].y);
        float centerA=frac(bassCenter+frequency*0.5);
        float centerB=frac(bassCenter-frequency*0.5);
        float peakShape=max(bumpLobe(t,centerA,sigma),bumpLobe(t,centerB,sigma))*peakAmount;
        lobes=max(lobes,peakShape);
    }
    float surge=max(energy,bassBurst*bassNear);
    float protrusion=(maxDepth-idleDepth)*(1.0+2.5*surge)*bumpStrength*lobes;
    float retract=saturate(peakMeta.z);
    // Same three-layer light as the Windows app: a wide soft haze, a glow and a sharper line, each fading with distance
    // from the screen edge (or from the pill). How far they reach and how bright they are follow the music.
    float flash=saturate((bassEnergy-0.10)*1.8);
    float core=clamp(shape.x*(1.0+flash*0.25*max(0.0,timing.w)),1.5,40.0);
    float stretchEnv=1.0;
    if(motion.z>0.5) {
        // Same shape as the app: a flat-topped stretch centred on the travelling head, easing out in a round curve at both ends.
        float head=frac(timing.x*(0.03+timing.y*0.12));
        float halfLen=max(0.03,motion.w*0.5);
        float u=wrappedDistance(t,head)/halfLen;
        stretchEnv=(u<=0.6)?1.0:((u>=1.0)?0.0:0.5*(1.0+cos(3.14159265*(u-0.6)/0.4)));
    }
    // Smooth, continuous loudness along the edge (the bands are already blurred and eased in time), like the app.
    float specHere=audioAt(d);
    float lvl=saturate(specHere+0.25*flash*max(0.0,timing.w)*specHere);
    float idleG=saturate(controls.y);
    float peakG=0.85+0.15*flash;
    float gain=idleG+(1.0-idleG)*(0.35+0.65*saturate(lvl*1.25))*peakG;
    float lg=pow(saturate(gain),1.1)*((motion.z>0.5)?pow(stretchEnv,1.2):1.0);
    float heightK=0.5+6.0*max(0.0,shape.w);
    float maxT=min((float)w,(float)h)*0.12;
    float hazeK=max(0.0,shape.z);
    float hazeDepth=(core*2.0+hazeK*70.0)*(0.5+max(0.0,shape.y));
    float hazeAlpha=0.35+0.55*hazeK;
    float dH=clamp(hazeDepth*(0.35+0.75*lvl)*(0.35+0.65*stretchEnv),1.0,maxT);
    float dG=clamp(core*3.0*(0.6+0.5*heightK*lvl)*(0.5+0.5*stretchEnv),1.0,30.0);
    float dL=clamp(core*1.3*(0.6+0.5*heightK*lvl)*(0.6+0.4*stretchEnv),1.5,26.0);
    // Pull-back / coming in: the light droops towards the edge (depths shrink) while it fades, so it never ends as a thin line.
    float rk=pow(saturate(1.0-retract),1.7);
    dH*=rk; dG*=rk; dL*=rk;
    float lineExp=0.35+0.65*saturate(timing.z);
    float alpha=0.0;
    if(inward<dH) { float u=1.0-inward/dH; alpha+=hazeAlpha*lg*u*sqrt(u); }
    if(inward<dG) { float u=1.0-inward/dG; alpha+=0.55*lg*u*u; }
    if(inward<dL) { float u=1.0-inward/dL; alpha+=min(1.0,0.95*lg+0.1*stretchEnv*stretchEnv)*pow(u,lineExp); }
    alpha=min(1.0,alpha);
    if(sdf>0.0) alpha=0.0;
    alpha*=1.0-smoothstep(0.12,0.8,retract);
    float4 c=paletteAt(t);
    float whiteLift=flash*0.3;
    float3 rgb=lerp(c.rgb,1.0,saturate(whiteLift));
    if(bassFlash.w>0.0) rgb=lerp(rgb,bassFlash.rgb,saturate(timing.w*1.3*bassFlash.w)); // optional colour flash on every bass hit
    outputImage[id.xy]=float4(rgb*alpha,alpha);
}
)HLSL";

static HRESULT createSurface(Renderer* r, UINT w, UINT h) {
    if (r->outputUav) { r->outputUav->Release(); r->outputUav=nullptr; }
    if (r->output) { r->output->Release(); r->output=nullptr; }
    if (r->staging) { r->staging->Release(); r->staging=nullptr; }
    D3D11_TEXTURE2D_DESC d{}; d.Width=w; d.Height=h; d.MipLevels=1; d.ArraySize=1;
    d.Format=DXGI_FORMAT_R8G8B8A8_UNORM; d.SampleDesc.Count=1;
    d.Usage=D3D11_USAGE_DEFAULT; d.BindFlags=D3D11_BIND_UNORDERED_ACCESS;
    HRESULT hr=r->device->CreateTexture2D(&d,nullptr,&r->output); if(FAILED(hr)) return hr;
    D3D11_UNORDERED_ACCESS_VIEW_DESC u{}; u.Format=d.Format; u.ViewDimension=D3D11_UAV_DIMENSION_TEXTURE2D;
    hr=r->device->CreateUnorderedAccessView(r->output,&u,&r->outputUav); if(FAILED(hr)) return hr;
    d.Usage=D3D11_USAGE_STAGING; d.BindFlags=0; d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    hr=r->device->CreateTexture2D(&d,nullptr,&r->staging); if(FAILED(hr)) return hr;
    r->width=w; r->height=h; return S_OK;
}

extern "C" __declspec(dllexport) int __stdcall AuraD3D11Create(void** out, UINT w, UINT h) {
    if(!out||!w||!h) return E_INVALIDARG;
    *out=nullptr;
    Renderer* r=new(std::nothrow) Renderer(); if(!r) return E_OUTOFMEMORY;
    IDXGIFactory1* factory=nullptr; IDXGIAdapter1* chosen=nullptr;
    HRESULT hr=CreateDXGIFactory1(__uuidof(IDXGIFactory1),(void**)&factory);
    if(SUCCEEDED(hr)) {
        for(UINT i=0;;++i) {
            IDXGIAdapter1* a=nullptr; if(factory->EnumAdapters1(i,&a)==DXGI_ERROR_NOT_FOUND) break;
            DXGI_ADAPTER_DESC1 desc{}; a->GetDesc1(&desc);
            if(!(desc.Flags&DXGI_ADAPTER_FLAG_SOFTWARE) && (desc.VendorId==0x1002 || desc.VendorId==0x10DE)) {
                chosen=a; break;
            }
            a->Release();
        }
    }
    D3D_FEATURE_LEVEL level{};
    if(chosen) {
        DXGI_ADAPTER_DESC1 desc{}; chosen->GetDesc1(&desc);
        wcsncpy_s(r->adapterName,desc.Description,_TRUNCATE);
        hr=D3D11CreateDevice(chosen,D3D_DRIVER_TYPE_UNKNOWN,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            nullptr,0,D3D11_SDK_VERSION,&r->device,&level,&r->context);
    }
    else hr=E_FAIL;
    if(chosen) chosen->Release(); if(factory) factory->Release();
    if(FAILED(hr)) hr=D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        nullptr,0,D3D11_SDK_VERSION,&r->device,&level,&r->context);
    if(FAILED(hr)) { delete r; return hr; }
    ID3DBlob *code=nullptr,*errors=nullptr;
    hr=D3DCompile(shaderSource,strlen(shaderSource),"AuraWinD3D11",nullptr,nullptr,"main","cs_5_0",
        D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&errors);
    if(errors) { strncpy(g_lastError,(const char*)errors->GetBufferPointer(),sizeof(g_lastError)-1); errors->Release(); }
    if(SUCCEEDED(hr)) hr=r->device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,&r->shader);
    if(code) code->Release();
    if(SUCCEEDED(hr)) {
        D3D11_BUFFER_DESC b{}; b.ByteWidth=sizeof(Params); b.Usage=D3D11_USAGE_DEFAULT;
        b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        hr=r->device->CreateBuffer(&b,nullptr,&r->constants);
    }
    if(SUCCEEDED(hr)) hr=createSurface(r,w,h);
    if(FAILED(hr)) { delete r; return hr; }
    *out=r; return S_OK;
}


static float hash01(unsigned n, unsigned salt) {
    unsigned h=n*2654435761u ^ salt*40503u;
    h^=h>>15; h*=2246822519u; h^=h>>13; h*=3266489917u; h^=h>>16;
    return (float)(h&0xFFFFFF)/16777216.0f;
}
// Point at fraction f round the (inset, rounded) screen outline and the unit vector pointing inward.
static void outlinePoint(float f, float W, float H, float inset, float radius, float& x, float& y, float& nx, float& ny) {
    float w=std::max(1.0f,W-2*inset), h=std::max(1.0f,H-2*inset);
    float R=std::min(radius,std::min(w,h)*0.5f);
    float top=w-2*R, side=h-2*R, q=1.57079632679f*R;
    float per=2*top+2*side+4*q;
    float pos=f-std::floor(f); pos*=per;
    float s1=top, s2=s1+q, s3=s2+side, s4=s3+q, s5=s4+top, s6=s5+q, s7=s6+side;
    float x0=inset, y0=inset, a;
    if(pos<s1) { x=x0+R+pos; y=y0; nx=0; ny=1; }
    else if(pos<s2) { a=R>0.001f?(pos-s1)/R:0; x=x0+w-R+R*std::sin(a); y=y0+R-R*std::cos(a); nx=-std::sin(a); ny=std::cos(a); }
    else if(pos<s3) { x=x0+w; y=y0+R+(pos-s2); nx=-1; ny=0; }
    else if(pos<s4) { a=R>0.001f?(pos-s3)/R:0; x=x0+w-R+R*std::cos(a); y=y0+h-R+R*std::sin(a); nx=-std::cos(a); ny=-std::sin(a); }
    else if(pos<s5) { x=x0+w-R-(pos-s4); y=y0+h; nx=0; ny=-1; }
    else if(pos<s6) { a=R>0.001f?(pos-s5)/R:0; x=x0+R-R*std::sin(a); y=y0+h-R+R*std::cos(a); nx=std::sin(a); ny=-std::cos(a); }
    else if(pos<s7) { x=x0; y=y0+h-R-(pos-s6); nx=1; ny=0; }
    else { a=R>0.001f?(pos-s7)/R:0; x=x0+R-R*std::cos(a); y=y0+R-R*std::sin(a); nx=std::cos(a); ny=std::sin(a); }
}
// Hard-edged white dot, blended into the premultiplied BGRA picture.
static void blendDot(unsigned char* dib, UINT w, UINT h, float cx, float cy, float r, float opacity) {
    int x0=(int)std::floor(cx-r-1), x1=(int)std::ceil(cx+r+1), y0=(int)std::floor(cy-r-1), y1=(int)std::ceil(cy+r+1);
    for(int y=std::max(0,y0);y<=std::min((int)h-1,y1);++y)
        for(int x=std::max(0,x0);x<=std::min((int)w-1,x1);++x) {
            float dx=x+0.5f-cx, dy=y+0.5f-cy, d=std::sqrt(dx*dx+dy*dy);
            float cov=std::min(1.0f,std::max(0.0f,r+0.5f-d));
            float a=cov*opacity; if(a<=0.003f) continue;
            unsigned char* p=dib+((size_t)y*w+x)*4;
            for(int c=0;c<4;++c) p[c]=(unsigned char)std::min(255.0f,p[c]*(1.0f-a)+255.0f*a);
        }
}
// XMB-style sparkles: many tiny sharp white points that twinkle in and out and drift along the lit edge.
// A point is only drawn where the light is lit (its strength follows the picture's own alpha there).
static void drawSparkles(unsigned char* dib, UINT w, UINT h, float inset, float radius, float now) {
    const int count=620;
    float scale=std::max(1.0f,std::min((float)w,(float)h)/1080.0f);
    for(int n=0;n<count;++n) {
        float life=1.8f+3.2f*hash01(n,1);
        float t=now/life+hash01(n,2)*10.0f;
        int cycle=(int)std::floor(t);
        float ph=t-cycle;
        float f0=hash01(n*131+cycle,3);
        float f=f0+(hash01(n,4)-0.5f)*0.02f*ph*life;
        float fade=ph<0.25f?ph/0.25f:(1.0f-ph)/0.75f;
        fade=fade*fade*(3.0f-2.0f*fade);
        float dd=(4.0f+40.0f*hash01(n*131+cycle,5)+8.0f*ph)*scale;
        float x,y,nx,ny; outlinePoint(f,(float)w,(float)h,inset,radius,x,y,nx,ny);
        x=std::round(x+nx*dd); y=std::round(y+ny*dd);
        int ix=(int)x, iy=(int)y; if(ix<0||iy<0||ix>=(int)w||iy>=(int)h) continue;
        float amp=std::min(1.0f,dib[((size_t)iy*w+ix)*4+3]/255.0f*1.3f);
        if(amp<0.1f) continue;
        float r=std::round((0.7f+0.9f*hash01(n,6))*scale*(0.8f+0.3f*fade)*2.0f)/2.0f;
        float op=std::min(1.0f,amp*fade);
        blendDot(dib,w,h,x,y,r*2.4f,op*0.27f);
        blendDot(dib,w,h,x,y,r,op);
    }
}

extern "C" __declspec(dllexport) int __stdcall AuraD3D11Draw(void* handle, unsigned char* dib,
    UINT w, UINT h, float inset, float radius, float thickness, float glow, float haze,
    float bumps, float reactivity, float flow, float stretch, float length, float now, float speed,
    float roundness, float beatPunch, float bassControl, float idle, float retract,
    float notchL, float notchT, float notchR, float notchB, float notchGap, float sparkles, float notchRadius,
    float bassR, float bassG, float bassB, float bassStrength,
    const float* colors, const float* spectrum) {
    Renderer* r=(Renderer*)handle; if(!r||!dib||!colors||!spectrum) return E_INVALIDARG;
    HRESULT hr=S_OK; if(r->width!=w||r->height!=h) hr=createSurface(r,w,h); if(FAILED(hr)) return hr;
    Params p{}; p.dimensions[0]=(float)w; p.dimensions[1]=(float)h; p.dimensions[2]=inset; p.dimensions[3]=radius;
    p.shape[0]=thickness; p.shape[1]=glow; p.shape[2]=haze; p.shape[3]=bumps;
    p.motion[0]=reactivity; p.motion[1]=flow; p.motion[2]=stretch; p.motion[3]=length;
    p.timing[0]=now; p.timing[1]=speed; p.timing[2]=roundness; p.timing[3]=beatPunch;
    p.controls[0]=bassControl; p.controls[1]=idle;
    float midHighPower=0.0f, vocalPower=0.0f;
    for(UINT i=12;i<64;++i) midHighPower+=spectrum[i]*spectrum[i];
    for(UINT i=12;i<44;++i) vocalPower+=spectrum[i]*spectrum[i];
    p.controls[2]=std::sqrt(midHighPower/52.0f);
    p.controls[3]=std::sqrt(vocalPower/32.0f);
    memcpy(p.colors,colors,sizeof(p.colors)); memcpy(p.spectrum,spectrum,sizeof(p.spectrum));
    UINT peakCount=0;
    float peakBands[32]{}, peakLevels[32]{};
    for(UINT i=1;i<63;++i) {
        float level=spectrum[i];
        if(level<0.025f || level<spectrum[i-1] || level<=spectrum[i+1]) continue;
        UINT slot=peakCount;
        if(peakCount<32) ++peakCount;
        else {
            slot=0;
            for(UINT j=1;j<32;++j) if(peakLevels[j]<peakLevels[slot]) slot=j;
            if(level<=peakLevels[slot]) continue;
        }
        peakBands[slot]=(float)i/63.0f;
        peakLevels[slot]=level;
    }
    for(UINT i=0;i<peakCount;++i) {
        p.peaks[i*4]=peakBands[i];
        p.peaks[i*4+1]=peakLevels[i];
    }
    p.peakMeta[0]=(float)peakCount;
    p.peakMeta[2]=std::clamp(retract,0.0f,1.0f);
    if(notchR-notchL>8.0f && notchB-notchT>4.0f) {
        p.notch[0]=notchL; p.notch[1]=notchT; p.notch[2]=notchR; p.notch[3]=notchB;
        p.notch2[0]=notchGap; p.notch2[1]=1.0f; p.notch2[2]=notchRadius>1.0f?notchRadius:14.0f;
    }
    p.bassFlash[0]=bassR; p.bassFlash[1]=bassG; p.bassFlash[2]=bassB; p.bassFlash[3]=std::clamp(bassStrength,0.0f,1.0f);
    r->context->UpdateSubresource(r->constants,0,nullptr,&p,0,0);
    r->context->CSSetShader(r->shader,nullptr,0); r->context->CSSetConstantBuffers(0,1,&r->constants);
    r->context->CSSetUnorderedAccessViews(0,1,&r->outputUav,nullptr);
    r->context->Dispatch((w+15)/16,(h+15)/16,1);
    ID3D11UnorderedAccessView* nullUav=nullptr; r->context->CSSetUnorderedAccessViews(0,1,&nullUav,nullptr);
    r->context->CopyResource(r->staging,r->output);
    D3D11_MAPPED_SUBRESOURCE mapped{}; hr=r->context->Map(r->staging,0,D3D11_MAP_READ,0,&mapped);
    if(FAILED(hr)) return hr;
    for(UINT y=0;y<h;++y) {
        const unsigned char* src=(const unsigned char*)mapped.pData+(size_t)y*mapped.RowPitch;
        unsigned char* dst=dib+(size_t)y*w*4;
        for(UINT x=0;x<w;++x) { dst[x*4+0]=src[x*4+2]; dst[x*4+1]=src[x*4+1]; dst[x*4+2]=src[x*4+0]; dst[x*4+3]=src[x*4+3]; }
    }
    r->context->Unmap(r->staging,0);
    if(sparkles>0.5f) drawSparkles(dib,w,h,inset,radius,now);
    return S_OK;
}

// ---- Measuring the notch pill from the notch app's own window (our light can never be in that picture) ----
static HDC g_mdc=nullptr; static HBITMAP g_mbmp=nullptr, g_mold=nullptr; static void* g_mbits=nullptr; static int g_mw=0, g_mh=0;
// PILL-BEGIN  (plain C++, no Windows calls, so it can be tested anywhere)
struct PillView { const unsigned char* px; int winW, needH, dx, dy, stripW, rows; };
struct PillShape { int L, T, R, B, rad; bool edge; };

// Finds the drawn shape in the middle of the strip. A pixel counts when it is stronger than the given transparency / brightness.
// edge = some row is drawn (nearly) right across, so the shape's own outline or body was really seen.
static bool pillShape(const PillView& v, int minA, int minC, PillShape& s) {
    auto on=[&](int x,int y)->bool {
        int wx=x-v.dx, wy=y-v.dy;
        if(x<0||x>=v.stripW||wx<0||wx>=v.winW||wy<0||wy>=v.needH) return false;
        const unsigned char* p=v.px+((size_t)wy*v.winW+wx)*4;
        if(p[3]>0&&p[3]<255) return p[3]>minA;                       // real transparency
        return std::max((int)p[0],std::max((int)p[1],(int)p[2]))>minC; // none given: anything that isn't black
    };
    int cx=v.stripW/2, rows=v.rows, stripW=v.stripW;
    std::vector<int> rl(rows,-1), rr(rows,-1);
    for(int y=0;y<rows;++y) {
        int x0=-1;
        for(int d=0;d<stripW/2;++d) { if(on(cx+d,y)) { x0=cx+d; break; } if(on(cx-d,y)) { x0=cx-d; break; } }
        if(x0<0) continue;
        int l=x0, r=x0, gap=0;
        for(int x=x0-1;x>=0;--x) { if(on(x,y)) { l=x; gap=0; } else if(++gap>120) break; }
        gap=0;
        for(int x=x0+1;x<stripW;++x) { if(on(x,y)) { r=x; gap=0; } else if(++gap>120) break; }
        if(r-l+1>=24) { rl[y]=l; rr[y]=r; }
    }
    int top=-1;
    for(int y=0;y<rows;++y) if(rl[y]>=0) { top=y; break; }
    if(top<0) return false;
    // the whole connected shape counts: an open menu is one bigger shape (many empty rows in a row end it)
    int bottom=top+1, empty=0;
    for(int y=top+1;y<rows;++y) { if(rl[y]>=0) { bottom=y+1; empty=0; } else if(++empty>60) break; }
    if(bottom-top<8) return false;
    int L=stripW, R=0;
    for(int y=top;y<bottom;++y) if(rl[y]>=0) { L=std::min(L,rl[y]); R=std::max(R,rr[y]+1); }
    if(R-L>=stripW-4 || R-L>stripW*0.75f) return false; // (nearly) the whole strip: a bar or backdrop, not a pill
    s.edge=false;
    for(int y=top;y<bottom && !s.edge;++y) {
        if(rl[y]<0) continue;
        int cnt=0; for(int x=L;x<R;++x) if(on(x,y)) ++cnt;
        if(cnt>=(R-L)*0.6f) s.edge=true;
    }
    int rad=0;
    for(int k=0;k<(bottom-top)/2;++k) { int y=bottom-1-k; if(rl[y]>=0 && (rr[y]+1-rl[y])>=(R-L)-2) { rad=k+1; break; } }
    if(rad<=0) rad=14;
    s.rad=std::max(6,std::min(rad,std::min(48,std::min((R-L)/2,(bottom-top)/2))));
    s.L=L; s.T=top; s.R=R; s.B=bottom;
    return true;
}

// 0 = nothing there, 1 = a pill (or a menu) with a known outline, 2 = something is drawn but its outline can't be told.
// out: left, top, right, bottom, corner radius, attached to the top edge, how it was found (1 faint, 2 clear, 3 worked out).
static int pillFind(const PillView& v, float* out) {
    PillShape faint{}, clear{}, s{};
    bool hasFaint=pillShape(v,2,1,faint), hasClear=pillShape(v,16,6,clear);
    int how=0;
    // Glass pills are mostly the blurred screen behind them: in the window's own picture their body is only a breath of colour.
    // So the faint reading comes first; when it is clearly bigger all round than a solid shape, that is just the shape's shadow.
    bool shadow=hasFaint&&hasClear&&clear.edge&&clear.L-faint.L>5&&faint.R-clear.R>5&&faint.B-clear.B>5
        &&clear.L-faint.L<32&&faint.R-clear.R<32;
    if(hasFaint&&faint.edge&&!shadow) { s=faint; how=1; }
    else if(hasClear&&clear.edge) { s=clear; how=2; }
    else if(hasFaint||hasClear) {
        s=hasFaint?faint:clear;
        // Only the contents can be seen: cover picture on the left, words, bars on the right. The pill is centred on the display and its
        // margins follow the cover's size, so the outline can be worked out; if both sides don't agree, it isn't used.
        int h=s.B-s.T;
        float l=s.L-h*0.27f, r=s.R+h*0.58f, cx=v.stripW/2.0f;
        int seen=0, all=0;
        for(int y=s.T;y<s.B;++y) for(int x=s.L;x<s.L+h;++x) {
            int wx=x-v.dx, wy=y-v.dy; ++all;
            if(wx<0||wx>=v.winW||wy<0||wy>=v.needH) continue;
            const unsigned char* p=v.px+((size_t)wy*v.winW+wx)*4;
            if(std::max((int)p[0],std::max((int)p[1],(int)p[2]))>6) ++seen;
        }
        if(h>=18&&h<=48&&s.R-s.L>h*2&&seen>all*0.5f&&fabsf((cx-l)-(r-cx))<h*0.6f) {
            float half=cx-l; int t=s.T-(int)(h*0.24f+0.5f);
            s.L=(int)(cx-half); s.R=(int)(cx+half+0.5f); s.T=t<=2?0:t; s.B+=(int)(h*0.17f+0.5f);
            s.rad=(int)(h*0.42f); how=3;
        }
    } else return 0;
    out[0]=(float)s.L; out[1]=(float)s.T; out[2]=(float)s.R; out[3]=(float)s.B;
    out[4]=(float)s.rad; out[5]=(s.T<=1)?1.0f:0.0f; out[6]=(float)how;
    return how?1:2;
}
// PILL-END

extern "C" __declspec(dllexport) int __stdcall AuraMeasurePill(HWND hwnd, int stripLeft, int stripTop, int stripW, int rows, float* out) {
    if(!hwnd||!out||!IsWindow(hwnd)||stripW<64||rows<8) return 0;
    RECT wr; if(!GetWindowRect(hwnd,&wr)) return 0;
    // The notch app's window does not have to cover the whole strip (it can be smaller or start lower after the pill / notch mode is
    // switched): what the window does not cover counts as empty.
    int winW=wr.right-wr.left, winH=wr.bottom-wr.top;
    int dx=wr.left-stripLeft, dy=wr.top-stripTop;   // the window's origin in strip coordinates
    int needH=std::min(winH,(int)(stripTop+rows-wr.top));
    if(winW<8||needH<8||dx>=stripW||dy>=rows) return 0;
    if(!g_mbmp||g_mw!=winW||g_mh!=needH) {
        if(g_mdc&&g_mold) SelectObject(g_mdc,g_mold);
        if(g_mbmp) DeleteObject(g_mbmp);
        HDC sdc=GetDC(nullptr);
        if(!g_mdc) g_mdc=CreateCompatibleDC(sdc);
        BITMAPINFO bi{}; bi.bmiHeader.biSize=sizeof(BITMAPINFOHEADER); bi.bmiHeader.biWidth=winW; bi.bmiHeader.biHeight=-needH;
        bi.bmiHeader.biPlanes=1; bi.bmiHeader.biBitCount=32;
        g_mbmp=CreateDIBSection(sdc,&bi,DIB_RGB_COLORS,&g_mbits,nullptr,0);
        ReleaseDC(nullptr,sdc);
        if(!g_mbmp||!g_mbits) { g_mbmp=nullptr; return 0; }
        g_mold=(HBITMAP)SelectObject(g_mdc,g_mbmp); g_mw=winW; g_mh=needH;
    }
    memset(g_mbits,0,(size_t)winW*needH*4);
    if(!PrintWindow(hwnd,g_mdc,2)) return 0; // 2 = PW_RENDERFULLCONTENT
    if(rows>700) return 0;
    PillView v{(const unsigned char*)g_mbits,winW,needH,dx,dy,stripW,rows};
    return pillFind(v,out);
}

extern "C" __declspec(dllexport) void __stdcall AuraD3D11LastError(char* out, UINT capacity) {
    if(!out||!capacity) return;
    strncpy(out,g_lastError,capacity-1); out[capacity-1]=0;
}
extern "C" __declspec(dllexport) void __stdcall AuraD3D11Destroy(void* handle) { delete (Renderer*)handle; }
extern "C" __declspec(dllexport) void __stdcall AuraD3D11AdapterName(void* handle, wchar_t* out, UINT capacity) {
    if(!out||!capacity) return;
    const wchar_t* name=handle?((Renderer*)handle)->adapterName:L"Direct3D hardware adapter";
    wcsncpy_s(out,capacity,name,_TRUNCATE);
}
