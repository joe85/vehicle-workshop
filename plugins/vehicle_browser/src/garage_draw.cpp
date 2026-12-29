#include "garage.hpp"
#include <algorithm>
#include <cmath>
#include <windows.h>

namespace workshop {
namespace {
using Color = unsigned;
constexpr Color pink = 0xff86ae, paper = 0xf7f7fa, muted = 0x92929c, ink = 0x20202c;
constexpr Color surface = 0x20202c;
constexpr float red(Color c) { return (c >> 16) / 255.f; }
constexpr float green(Color c) { return ((c >> 8) & 255) / 255.f; }
constexpr float blue(Color c) { return (c & 255) / 255.f; }
constexpr int left = VISE_TEXT_ALIGN_LEFT, right = VISE_TEXT_ALIGN_RIGHT, center = VISE_TEXT_ALIGN_CENTER;
constexpr int bold = VISE_TEXT_WEIGHT_BOLD, medium = VISE_TEXT_WEIGHT_SEMIBOLD;

std::string caps(std::string s) {
    for (char& ch : s) if (ch >= 'a' && ch <= 'z') ch -= 32;
    return s;
}

// Match the pause sidebar's 516 units per 1024 pixels of viewport height.
constexpr int logoLines[][4] = {
    {17,89,17,44},{17,44,64,20},{64,20,111,44},{111,44,111,89},
    {29,86,29,48},{29,48,99,48},{99,48,99,86},{30,61,98,61},
    {30,74,98,74},{37,87,16,107},{91,87,112,107},{64,85,64,90},{64,100,64,108}
};
struct Screen {
    const Draw& d;
    float k, width;
    explicit Screen(const Draw& draw) : d(draw), k(d.viewport_height / 1024.f),
        width(d.viewport_width / k) {}
    void gradient(float x,float y,float w,float h,Color a,Color b,float opacity=1) const {
        if (d.size >= offsetof(Draw,draw_rect_gradient)+sizeof(d.draw_rect_gradient) && d.draw_rect_gradient) {
            d.draw_rect_gradient(d.ctx,x*k,y*k,w*k,h*k,red(a),green(a),blue(a),opacity,
                                 red(b),green(b),blue(b),opacity,VISE_GRADIENT_HORIZONTAL);
        } else box(x,y,w,h,a,0,opacity);
    }
    void box(float x, float y, float w, float h, Color c, float radius = 0, float alpha = 1) const {
        d.draw_rect(d.ctx, x*k, y*k, w*k, h*k, red(c),green(c),blue(c),alpha,radius*k);
    }
    void text(float x, float cy, std::string_view s, float size, Color c, float limit,
              int align = left, int weight = medium) const {
        if (s.empty()) return;
        float w{}, h{};
        size *= k;
        d.measure_text_px(d.ctx, view(s), size, weight, &w, &h);
        if (w > limit*k) size *= limit*k/w;
        d.draw_text_px(d.ctx, x*k, cy*k-size*.5f, view(s), size, weight,
                        red(c),green(c),blue(c),1,align);
    }
    void line(float x, float y, float u, float v, Color color, float thickness) const {
        d.draw_line(d.ctx,x*k,y*k,u*k,v*k,red(color),green(color),blue(color),1,thickness*k);
    }
    void brand(uint32_t title, Section section) const {
        for (const auto& p : logoLines)
            line(434+p[0]*.43f,12+p[1]*.43f,434+p[2]*.43f,12+p[3]*.43f,pink,2.5f);
        if (title && d.draw_canvas(d.ctx,title,0,0,512*k,120*k,1,1,1,1)) return;
        text(32,42,"VEHICLE WORKSHOP",40,paper,365,left,bold);
        const char* tabs[]={"Vehicles","Options","Help"};
        for (int i=0;i<3;++i)
            text(110+144.f*i,90,tabs[i],29,int(section)==i?paper:muted,128,center);
    }
    void star(float x,float y) const {
        // Five-point outline, independent of the host's font coverage.
        constexpr float points[][2]={{0,-11},{3,-4},{11,-3},{5,2},{7,10},{0,6},{-7,10},{-5,2},{-11,-3},{-3,-4},{0,-11}};
        for (int i=1;i<=10;++i)
            line(x+points[i-1][0],y+points[i-1][1],x+points[i][0],y+points[i][1],pink,2.5f);
    }
};

// VISE limits each live canvas to 1024 px. Cache only the short static runs
// that need a condensed face. The vehicle names stay in VISE's UTF-8 renderer.
template<class Paint>
Image raster(int w, int h, int height, Paint draw, int fontWidth=0) {
    Image image{uint32_t(w),uint32_t(h),std::vector<uint8_t>(size_t(w)*h*4)};
    BITMAPINFO info{};
    info.bmiHeader={sizeof(BITMAPINFOHEADER),w,-h,1,32,BI_RGB};
    HDC dc=CreateCompatibleDC(nullptr);
    if (!dc) return {};
    void* pixels{};
    auto bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&pixels,nullptr,0);
    auto font=CreateFontW(-height,fontWidth,0,0,FW_BOLD,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,ANTIALIASED_QUALITY,DEFAULT_PITCH,L"Bahnschrift");
    if (bitmap && font && pixels) {
        auto oldBitmap=SelectObject(dc,bitmap);
        auto oldFont=SelectObject(dc,font);
        PatBlt(dc,0,0,w,h,BLACKNESS);
        SetTextColor(dc,RGB(255,255,255));
        SetBkMode(dc,TRANSPARENT);
        draw(dc);
        GdiFlush();
        for (size_t i=0;i<image.rgba.size();i+=4) {
            image.rgba[i]=image.rgba[i+1]=image.rgba[i+2]=249;
            image.rgba[i+3]=static_cast<uint8_t*>(pixels)[i];
        }
        SelectObject(dc,oldFont);
        SelectObject(dc,oldBitmap);
    } else image={};
    if (bitmap) DeleteObject(bitmap);
    if (font) DeleteObject(font);
    DeleteDC(dc);
    return image;
}

// Lay out the same slanted tabs and shoulder hints as the Help page.
// The selected tab uses cut-out type so the panel shows through the letters.
Image titleImage(Section section,bool pad,bool ps) {
    return raster(1024,240,68,[&](HDC dc) {
        SetTextCharacterExtra(dc,3);
        RECT title{62,22,842,150};
        DrawTextW(dc,L"VEHICLE WORKSHOP",-1,&title,DT_SINGLELINE|DT_VCENTER|DT_LEFT);
        auto font=CreateFontW(-50,18,0,0,FW_BOLD,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,ANTIALIASED_QUALITY,DEFAULT_PITCH,L"Bahnschrift");
        auto prev=SelectObject(dc,font);
        SetTextCharacterExtra(dc,2);
        SelectObject(dc,GetStockObject(DC_PEN));
        SelectObject(dc,GetStockObject(DC_BRUSH));
        const wchar_t* labels[]={L"VEHICLES",L"OPTIONS",L"HELP"};
        const int edges[]={147,417,679,879};
        for (int i=0;i<3;++i) {
            const bool active=int(section)==i;
            int x=edges[i],r=edges[i+1]-12;
            POINT pts[]={{x+9,141},{r+9,141},{r,207},{x,207}};
            SetDCPenColor(dc,active?0xffffff:0x656565);
            SetDCBrushColor(dc,active?0xffffff:0x292929);
            Polygon(dc,pts,4);
            RECT rect{x+5,140,r+5,207};
            SetTextColor(dc,active?0:0xffffff);
            DrawTextW(dc,labels[i],-1,&rect,DT_SINGLELINE|DT_VCENTER|DT_CENTER);
        }
        SetTextCharacterExtra(dc,0);
        for (int i=0;i<2;++i) {
            const int x=i?893:62;
            SetDCPenColor(dc,0);
            SetDCBrushColor(dc,0xffffff);
            RoundRect(dc,x+3,147,x+73,201,13,13);
            RECT rect{x,146,x+76,202};
            SetTextColor(dc,0);
            const wchar_t* key=pad?(ps?(i?L"R1":L"L1"):(i?L"RB":L"LB")):(i?L"E":L"Q");
            DrawTextW(dc,key,-1,&rect,DT_SINGLELINE|DT_VCENTER|DT_CENTER);
        }
        SelectObject(dc,prev);
        DeleteObject(font);
    },25);
}

// One cached RGBA pass. Supersample the lettering and key shapes together,
// then add a two-pixel outline without blurring the white face or its glyph.
Image promptImage(bool pad, bool ps, bool selected, bool saved, Section section, bool grid, bool detail) {
    constexpr int scale=3, width=1024, height=64;
    auto mask=raster(width*scale,height*scale,38*scale,[&](HDC dc) {
        int x=1016*scale;
        SetTextCharacterExtra(dc,scale);
        auto hint=[&](const wchar_t* label, const wchar_t* key, int button) {
            SIZE cap{};
            GetTextExtentPoint32W(dc,key,int(wcslen(key)),&cap);
            const int w=pad?40*scale:std::max(40*scale,int(cap.cx)+18*scale);
            x-=w;
            const int cx=x+w/2, cy=32*scale;
            RECT rect{x,10*scale,x+w,54*scale};
            SelectObject(dc,GetStockObject(WHITE_BRUSH));
            SelectObject(dc,GetStockObject(NULL_PEN));
            if (pad) Ellipse(dc,x,12*scale,x+w,52*scale);
            else RoundRect(dc,x,11*scale,x+w,53*scale,8*scale,8*scale);
            if (pad && ps) {
                auto pen=CreatePen(PS_SOLID,button==1?13:11,RGB(0,0,0));
                auto old=SelectObject(dc,pen);
                SelectObject(dc,GetStockObject(NULL_BRUSH));
                auto line=[&](int x1,int y1,int x2,int y2) {
                    MoveToEx(dc,cx+x1*scale,cy+y1*scale,nullptr);
                    LineTo(dc,cx+x2*scale,cy+y2*scale);
                };
                if (button==0) Ellipse(dc,cx-36,cy-36,cx+37,cy+37);
                if (button==1) {
                    line(-9,-9,9,9);
                    line(-9,9,9,-9);
                }
                if (button==2) Rectangle(dc,cx-31,cy-31,cx+32,cy+32);
                if (button==3) {
                    POINT pts[]={{cx,cy-37},{cx+36,cy+27},{cx-36,cy+27},{cx,cy-37}};
                    Polyline(dc,pts,4);
                }
                SelectObject(dc,old);
                DeleteObject(pen);
            } else {
                SetTextColor(dc,RGB(0,0,0));
                DrawTextW(dc,key,-1,&rect,DT_SINGLELINE|DT_VCENTER|DT_CENTER);
                SetTextColor(dc,RGB(255,255,255));
            }
            SIZE extent{};
            GetTextExtentPoint32W(dc,label,int(wcslen(label)),&extent);
            x-=extent.cx+15*scale;
            rect={x,-5,x+extent.cx+6*scale,height*scale-5};
            DrawTextW(dc,label,-1,&rect,DT_SINGLELINE|DT_VCENTER|DT_LEFT);
            OffsetRect(&rect,scale,0);
            DrawTextW(dc,label,-1,&rect,DT_SINGLELINE|DT_VCENTER|DT_LEFT);
            x-=28*scale;
        };
        hint(L"BACK",pad?L"B":L"Esc",0);
        if (section==Section::Options) hint(L"CHANGE",pad?L"A":L"Enter",1);
        if (selected && !grid) hint(L"SELECT",pad?L"A":L"Enter",1);
        if (selected && grid) {
            hint(L"SPAWN",pad?L"A":L"Enter",1);
            hint(detail?L"CAMERA":L"VIEW",pad?L"X":L"V",2);
            hint(saved?L"UNFAVORITE":L"FAVORITE",pad?L"Y":L"F",3);
        }
    },16*scale);
    if (!mask) return {};
    Image result{width,height,std::vector<uint8_t>(width*height*4)};
    for (int y=0;y<height;++y) for (int x=0;x<width;++x) {
        int coverage=0;
        for (int dy=0;dy<scale;++dy) for (int dx=0;dx<scale;++dx)
            coverage+=mask.rgba[((y*scale+dy)*mask.width+x*scale+dx)*4+3];
        if (!coverage) continue;
        auto value=uint8_t((coverage+4)/(scale*scale));
        auto* pixel=result.rgba.data()+(y*width+x)*4;
        pixel[0]=pixel[1]=pixel[2]=value;
        for (int dy=-2;dy<=2;++dy) for (int dx=-2;dx<=2;++dx) {
            if (dx*dx+dy*dy>5 || x+dx<0 || x+dx>=width || y+dy<0 || y+dy>=height) continue;
            auto& alpha=result.rgba[((y+dy)*width+x+dx)*4+3];
            alpha=std::max(alpha,value);
        }
    }
    return result;
}
}

Image garageIcon(bool focused) {
    Image img{128,128,std::vector<uint8_t>(128*128*4)};
    for (int y=0;y<128;++y) for (int x=0;x<128;++x) {
        float coverage=0;
        for (auto& p : logoLines) {
            const float u=float(p[2]-p[0]), v=float(p[3]-p[1]);
            const float dx=x+.5f-p[0], dy=y+.5f-p[1];
            const float t=std::clamp((dx*u+dy*v)/(u*u+v*v),0.f,1.f);
            coverage=std::max(coverage,3.65f-std::hypot(dx-t*u,dy-t*v));
        }
        auto* pixel=img.rgba.data()+(y*128+x)*4;
        pixel[0]=pixel[1]=pixel[2]=focused?16:255;
        pixel[3]=uint8_t(255*std::min(coverage,1.f));
    }
    return img;
}

void Garage::Tile::release(const Draw& d) {
    if (canvas && d.size >= offsetof(Draw,destroy_canvas)+sizeof(d.destroy_canvas) && d.destroy_canvas)
        d.destroy_canvas(d.ctx,canvas);
    *this = {};
}

void Garage::Tile::upload(const Draw& d, const Image& image) {
    loaded = true;
    if (!image) return;
    aspect = float(image.width)/image.height;
    canvas = d.create_canvas(d.ctx,image.width,image.height);
    if (canvas && !d.update_canvas(d.ctx,canvas,image.rgba.data(),image.rgba.size(),4*image.width)) {
        d.destroy_canvas(d.ctx,canvas);
        canvas = 0;
    }
}

void Garage::release(const Draw& d, Worker& worker) {
    heading_.release(d);
    hints_.release(d);
    releaseGrid(d,worker);
    headerState_=hintState_=-1;
    releasePhoto(d,worker);
}

void Garage::releasePhoto(const Draw& d, Worker& worker) {
    if (!photo_.id.empty() && !photo_.loaded) worker.cancel();
    photo_.release(d);
}

void Garage::releaseGrid(const Draw& d, Worker& worker) {
    if (pendingTile_!=pageSize) worker.cancel();
    pendingTile_=pageSize;
    for (auto& tile : tiles_) tile.release(d);
}

void Garage::paintGrid(const Draw& d, Worker& worker) {
    const Screen s(d);
    const size_t first=index_/pageSize*pageSize;
    const size_t count=std::min(pageSize,visible_.size()-first);
    const float gap=16, width=std::min(378.f,(s.width-600-2*gap)/3);
    const float height=width*.5f, caption=44;
    const float start=516+(s.width-516-3*width-2*gap)*.5f;
    const float top=483-(3*(height+caption)+2*gap)*.5f;
    const auto& category=categories_[tab_];
    s.text(start,top-39,caps(category.name),31,paper,width*2,left,bold);
    s.text(start+width*3+gap*2,top-39,std::to_string(1+first/pageSize)+" / "+
           std::to_string((visible_.size()+pageSize-1)/pageSize),28,paper,width,right);

    // Use one outstanding decode. Cancel it before reusing a tile for another
    // car so that a rapid page change can never show a stale thumbnail.
    for (size_t i=0;i<pageSize;++i) {
        auto& tile=tiles_[i];
        if (i<count && tile.id==catalog_.cars[visible_[first+i]].id) continue;
        if (pendingTile_==i) {
            worker.cancel();
            pendingTile_=pageSize;
        }
        tile.release(d);
        if (i<count) tile.id=catalog_.cars[visible_[first+i]].id;
    }
    if (pendingTile_!=pageSize) {
        if (auto image=worker.takeImage()) {
            tiles_[pendingTile_].upload(d,*image);
            pendingTile_=pageSize;
        }
    }
    if (pendingTile_==pageSize) {
        for (size_t i=0;i<count;++i) {
            if (tiles_[i].loaded) continue;
            worker.request(tiles_[i].id);
            pendingTile_=i;
            break;
        }
    }
    for (size_t i=0;i<count;++i) {
        const auto& car=catalog_.cars[visible_[first+i]];
        const auto& tile=tiles_[i];
        const bool selected=grid_ && first+i==index_;
        const float x=start+(i%columns)*(width+gap), y=top+(i/columns)*(height+caption+gap);
        if (selected) s.box(x-4,y-4,width+8,height+caption+8,paper);
        s.box(x,y,width,height,ink,0,.93f);
        if (tile.canvas) {
            const float iw=std::min(width,height*tile.aspect), ih=iw/tile.aspect;
            d.draw_canvas(d.ctx,tile.canvas,(x+(width-iw)/2)*s.k,(y+(height-ih)/2)*s.k,
                          iw*s.k,ih*s.k,1,1,1,1);
        } else {
            s.text(x+width/2,y+height/2,tile.loaded?"Preview unavailable":"Loading...",
                   24,muted,width-20,center);
        }
        if (selected) s.gradient(x,y+height,width,caption,paper,0xbdbdc6);
        else s.box(x,y+height,width,caption,surface,0,.95f);
        const bool star=favorite(car);
        auto label=showMake_ && !car.make.empty() && !car.name.starts_with(car.make)
            ? car.make+" "+car.name : car.name;
        if (car.name.find(' ')==std::string::npos) label=caps(label);
        s.text(x+14,y+height+caption/2-1,label,27,selected?ink:paper,width-(star?58:28));
        if (star) s.star(x+width-22,y+height+caption/2);
    }
}

void Garage::paint(const Draw& d, Worker& worker, bool scanning, bool pad, bool inside, std::string_view status, bool sony) {
    if (!std::isfinite(d.viewport_width) || !std::isfinite(d.viewport_height)
        || d.viewport_height < 1 || d.viewport_width < d.viewport_height) return;
    const Screen s(d);
    s.gradient(0,0,516,1024,surface,0x292936);
    const bool ps=sony;
    const int header=int(section_)*4+int(pad)+2*ps;
    if (headerState_!=header) {
        heading_.release(d);
        heading_.upload(d,titleImage(section_,pad,ps));
        headerState_=header;
    }
    s.brand(heading_.canvas,section_);
    const bool vehicles=section_==Section::Vehicles;
    const auto n = scanning || !vehicles ? 0 : visible_.size();
    auto divider = [&](float y) { s.box(31,y,485,1.25f,paper,0,.14f); };
    const float w = std::min(822.f,s.width-630), x = 516+(s.width-516-w)/2;
    auto highlight = [&](float y) {
        s.box(31,y,205,57,0xf9f9f9);
        s.gradient(236,y,249,57,0xf9f9f9,0x63636b);
        s.box(484,y,1,57,paper,0,.32f);
    };
    if (!vehicles || !n || detail_) releaseGrid(d,worker);
    if (!vehicles || !n || !detail_) releasePhoto(d,worker);
    if (!vehicles) {
        const bool options=section_==Section::Options;
        const char* settings[]={"Spawn Location","Show Make","Menu Sounds","Spawn Effect"};
        const char* topics[]={"Browse Vehicles","Camera Views","Favorites & Recent","Spawn a Vehicle"};
        const int current=options?option_:topic_;
        constexpr int count=4;
        const auto label=[&](int i){return options?settings[i]:topics[i];};
        for (int i=0;i<count;++i) {
            const float y=181+59.f*i;
            const auto color=i==current?ink:paper;
            if (i==current) highlight(y);
            else if (i+1!=current) divider(y+57);
            s.text(47,y+27,label(i),31,color,options?240.f:417.f);
            if (options) {
                const char* modes[]={"Instant","Transporter","Lightning"};
                const auto value=i==0 ? (inside?"Inside":"Ahead") : i==3 ? modes[int(effect_)] :
                                 (i==1?showMake_:sound_) ? "On" : "Off";
                s.text(360,y+27,value,29,color,174,center);
                for (int sign : {-1,1}) for (int dy : {-1,1})
                    s.line(360.f+sign*100,y+28,360.f+sign*93,y+28+dy*7,color,2);
            }
        }
        using Lines=std::array<const char*,3>;
        const Lines detail[]={
            {"Choose a category, then press Right.",
             pad?"Use the D-pad to select a vehicle.":"Use the arrows to select a vehicle.",
             "Go back to change categories."},
            {pad?(ps?"Press Square for a larger view.":"Press X for a larger view."):
                  "Press V for a larger view.",
             "Press again to cycle through camera angles.",
             "Go back to return to the grid."},
            {pad?(ps?"Press Triangle to toggle a favorite.":"Press Y to toggle a favorite."):
                  "Press F to toggle a favorite.",
             "Favorites carry over between sessions.",
             "Recent lists your last 20 spawns this session."},
            {pad?(ps?"Press Cross to select a vehicle.":"Press A to select a vehicle."):
                  "Press Enter to select a vehicle.",
             "Spawning returns you to the game.",
             "Back returns to the pause menu."},
            {"Road vehicles seek nearby dry ground.",
             "Choose Inside to enter the driver's seat.",
             "Make sure the area in front of you is clear."},
            {"Include the manufacturer in vehicle names.",
             "Turn this off to see model names only.",
             "This setting lasts until you exit the game."},
            {"Play a short sound when you move between",
             "items, select an option or go back.",
             "This setting lasts until you exit the game."},
            {"Instant skips the arrival effects.",
             "Transporter builds the vehicle from sparks.",
             "Lightning strikes with a bright flash."}
        };
        if (options && hydraulicsOpen_) {
            const char* modes[]={"Rotation","Force","Clip"};
            s.box(x,181,w,236,surface,0,.95f);
            s.text(x+27,218,"Hydraulics",38,paper,w-54,left,bold);
            s.box(x+27,254,w-54,2,pink,0,.72f);
            for (int i=0;i<3;++i) {
                const float y=288+i*44.f;
                if (i==hydraulics_) {
                    s.box(x+27,y-18,w-54,36,0xf9f9f9);
                    s.text(x+40,y,"• "+std::string(modes[i]),31,ink,w-80);
                } else {
                    s.text(x+40,y,modes[i],31,paper,w-80);
                }
            }
            s.text(x+27,428,"Select to apply. Back cancels.",28,paper,w-54);
            return;
        }
        const auto& lines=detail[current+(options?4:0)];
        s.box(x,181,w,236,surface,0,.91f);
        s.text(x+27,218,label(current),38,paper,w-54,left,bold);
        s.box(x+27,254,w-54,2,pink,0,.72f);
        for (int i=0;i<3;++i) s.text(x+27,288+i*44.f,lines[i],31,paper,w-54);
    } else {
        for (size_t i=0;i<categories_.size();++i) {
            const auto& cat=categories_[i];
            const bool current=i==tab_;
            const auto color=current?ink:paper;
            const float y=181+59.f*i;
            if (current) highlight(y);
            else if (i+1!=tab_) divider(y+57);
            s.text(47,y+27,cat.name,32,color,307);
            s.text(453,y+27,std::to_string(cat.count),28,current?ink:muted,94,right);
            if (current && cat.count) for (int dy : {-1,1})
                s.line(474,y+28,467,y+28+dy*7,ink,2.5f);
        }
        s.text(48,879,inside?"Spawn Inside":"Spawn Ahead",26,paper,295);
        s.text(465,879,pad?(ps?"Share":"View"):"I",24,muted,100,right,bold);
        divider(917);
        s.text(33,946,"Vehicles",27,muted,263);
        s.text(476,946,std::to_string(n?index_+1:0)+" / "+std::to_string(n),25,paper,172,right,bold);
        if (!n) {
            s.box(x,412,w,90,surface,0,.94f);
            s.text(x+w/2,456,scanning?"Loading vehicles...":tab_==1?"No favorites yet":tab_==2?
                   "No recent vehicles":"No vehicles installed",31,paper,w-44,center);
        }
    }
    // Leave the game's blurred world visible on all sides of the preview.
    const float h = w*.5f, y = 475-h*.5f;
    if (n && !detail_) paintGrid(d,worker);
    if (n && detail_) {
        const auto& car = *selection();
        if (photo_.id!=car.id || photo_.angle!=angle_) {
            releasePhoto(d,worker);
            photo_.id=car.id;
            photo_.angle=angle_;
            worker.request(car.id,angle_);
        }
        if (!photo_.loaded) {
            if (auto image=worker.takeImage()) photo_.upload(d,*image);
        }
        s.box(x,y,w,h,ink);
        if (photo_.canvas) {
            const float iw = std::min(w,h*photo_.aspect), ih=iw/photo_.aspect;
            d.draw_canvas(d.ctx,photo_.canvas,(x+(w-iw)/2)*s.k,(y+(h-ih)/2)*s.k,iw*s.k,ih*s.k,1,1,1,1);
        } else {
            s.text(x+w/2,y+h/2,photo_.loaded?"Preview unavailable":"Loading...",23,muted,w-32,center);
        }
        const char* angles[] = {"Front three-quarter","Front","Side","Rear three-quarter"};
        s.box(x,y+h,w,62,surface,0,.97f);
        s.box(x,y+h,w,3,pink);
        s.text(x+24,y+h+30,caps(car.name),27,paper,w*.56f,left,bold);
        s.text(x+w-26,y+h+30,angles[int(angle_)],21,paper,w*.35f,right);
    }
    if (worker.saveFailed()) status="Could not save favorites";
    if (vehicles && !status.empty()) {
        s.box(x,879,w,56,ink,0,.95f);
        s.text(x+w/2,906,status,23,paper,w-34,center);
    }
    const bool saved=n && favorite(*selection());
    const int state=pad + 2*ps + 4*(n!=0) + 8*saved + 16*int(section_) + 64*grid_ + 128*detail_;
    if (state!=hintState_) {
        hints_.release(d);
        hints_.upload(d,promptImage(pad,ps,n!=0,saved,section_,grid_,detail_));
        hintState_=state;
    }
    // The parent page keeps its Photo Studio controls. Cover only their
    // corner, leaving the rest of the paused scene visible.
    const float width=std::min(665.f,s.width-530), height=width/16;
    const float rightEdge=s.width-32;
    constexpr float baseline=983.5f;
    const float x0=rightEdge-width, y0=baseline-height/2;
    // Symmetric feather around the stock controls. Start outside the
    // visible corner so there is no hard rectangle behind the hints.
    for (int i=32;i>0;--i) {
        const float dx=6.f*i, half=18.f+1.8f*i;
        s.box(s.width-452-dx,baseline-half,492+dx,2*half,0x20202c,
              6+dx*.17f,1.f/i);
    }
    if (hints_.canvas) {
        d.draw_canvas(d.ctx,hints_.canvas,std::round(x0*s.k),std::round(y0*s.k),
                      std::round(width*s.k),std::round(height*s.k),1,1,1,1);
    } else {
        s.text(rightEdge,983,!vehicles || !n ? (pad?"B Back":"Esc Back") : !grid_ ? (pad?"A Select   B Back":"Enter Select   Esc Back") : pad?"Y Favorite   X Camera   A Spawn   B Back":
            "F Favorite   V Camera   Enter Spawn   Esc Back",21,paper,width,right,bold);
    }
}
}
