#include "fixtures.hpp"
#include "garage.hpp"
#include "spawn_audio.hpp"
#include <numbers>
#include "pause.hpp"
#include <roapi.h>
#include <Xinput.h>
#include <set>
#include <hid_gamepad.hpp>

using namespace workshop;

struct Surface {
    Draw draw{};
    uint32_t next{};
    std::set<uint32_t> live;
    bool invalid{}, logo{}, unavailable{};
    Surface() {
        draw.size = sizeof(draw);
        draw.ctx = this;
        draw.viewport_width = 2560;
        draw.viewport_height = 1080;
        draw.draw_line = [](void*, float,float,float,float,float,float,float,float,float){};
        draw.draw_rect = [](void*, float,float,float,float,float,float,float,float,float){};
        draw.draw_text_px = [](void* ctx,float,float,vise_str_view_t msg,float,int,float,float,float,float,int){
            auto& s = *static_cast<Surface*>(ctx);
            auto text = std::string_view(msg.data,msg.len);
            if (text=="VEHICLE WORKSHOP") s.logo=true;
            if (text=="Preview unavailable") s.unavailable=true;
        };
        draw.measure_text_px = [](void*, vise_str_view_t,float,int,float*,float*){};
        draw.create_canvas = [](void* ctx,uint32_t w,uint32_t h){
            auto& s = *static_cast<Surface*>(ctx);
            if (!w || !h || w>1024 || h>1024) s.invalid=true;
            s.live.insert(++s.next);
            if (s.live.size()>11) s.invalid=true;
            return s.next;
        };
        draw.destroy_canvas = [](void* ctx,uint32_t id){
            auto& s = *static_cast<Surface*>(ctx);
            if (!s.live.erase(id)) s.invalid=true;
        };
        draw.update_canvas = [](void*,uint32_t,const uint8_t*,size_t,uint32_t){ return 1; };
        draw.draw_canvas = [](void* ctx,uint32_t id,float x,float y,float w,float h,float,float,float,float){
            auto& s = *static_cast<Surface*>(ctx);
            if (x<100 && y<100) s.logo=true;
            if (!s.live.contains(id) || x<0 || y<0 || x+w>s.draw.viewport_width || y+h>s.draw.viewport_height)
                s.invalid=true;
            return 1;
        };
    }
};

void checkSpatialAudio() {
    CHECK(effectPcm(SpawnEffect::Instant).empty());
    CHECK(effectPcm(SpawnEffect::Lightning).size()==268800);
    CHECK(effectPcm(SpawnEffect::Transporter).size()==259200);
    SpawnAudio audio;
    CHECK(audio.configure(SPEAKER_STEREO));
    for (auto effect : {SpawnEffect::Transporter, SpawnEffect::Lightning}) {
        SpawnSound source{effect,{15,10,3}};
        Listener listener{{10,10,3},{}};
        float gains[2]{};
        CHECK(audio.matrix(source,listener,gains) && gains[1]>gains[0]);
        listener.rotation.z=std::numbers::pi_v<float>;
        CHECK(audio.matrix(source,listener,gains) && gains[0]>gains[1]);
        const auto nearGain=gains[0];
        listener.position.x=-100;
        CHECK(audio.matrix(source,listener,gains) && gains[0]<nearGain*.2f);
        listener.position=source.origin;
        CHECK(audio.matrix(source,listener,gains) && gains[0]>0 && gains[1]>0);
        listener.rotation.z=std::numeric_limits<float>::quiet_NaN();
        CHECK(!audio.matrix(source,listener,gains));
    }
}

int main(int argc, char** argv) try {
    checkSpatialAudio();
    if (argc==2 && std::string_view(argv[1])=="--probe-effects") {
        Worker player({});
        for (auto effect : {SpawnEffect::Transporter, SpawnEffect::Lightning}) {
            player.listen({},SpawnSound{effect,{8,0,0}});
            for (int i=0; i<200 && !player.effectPlaying(); ++i) Sleep(10);
            CHECK(player.effectPlaying());
            for (int i=0;i<150;++i) {
                player.listen({{},{0,0,-std::min(1.f,i/90.f)*std::numbers::pi_v<float>}},std::nullopt);
                Sleep(20);
            }
        }
        return 0;
    }
    if (argc==2 && std::string_view(argv[1])=="--probe-audio") {
        CHECK(SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED)));
        MenuBank bank;
        CHECK(bank.load({}));
        for (auto cue : {Cue::Down, Cue::Select, Cue::Accept, Cue::Back}) {
            const auto& samples=bank.samples(cue);
            int peak=0;
            for (int value : samples) peak=std::max(peak,std::abs(value));
            std::cout<<samples.size()<<" frames, peak "<<peak<<"\n";
            CHECK(peak>100 && peak*MenuBank::level(cue)<32768);
        }
        Worker player({});
        player.play(Cue::Down);
        for (int i=0; i<200 && player.audioStatus()==Worker::AudioStatus::Idle; ++i) Sleep(10);
        CHECK(player.audioStatus()==Worker::AudioStatus::Playing);
        Sleep(150);
        return 0;
    }
    CHECK(SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED)));
    // Test the same R1 button over USB, Bluetooth enhanced and short reports.
    auto testR1=[](size_t bytes, uint8_t id, size_t offset) {
        std::vector<uint8_t> report(bytes);
        report[0]=id;
        report[offset]=0x08;
        report[offset+1]=0x02;
        vise_menu::GamepadSnapshot sample;
        CHECK(vise_menu::decode_sony_hid_report(0x0ce6,report,sample));
        CHECK(sonyButtons(sample)&XINPUT_GAMEPAD_RIGHT_SHOULDER);
    };
    testR1(64,1,8);
    testR1(78,0x31,9);
    testR1(10,1,5);
    // Simulate a core built with the extended 0.9.10 table.
    struct Extended {
        struct {
            uint32_t size, version, available, reserved;
            void* ctx;
            std::byte fields[offsetof(vise_gameui_api_v1,phone_select_poll)
                +sizeof(vise_gameui_api_v1::phone_select_poll)-offsetof(vise_gameui_api_v1,status)];
        } base;
        void (*extra[3])();
        vise_status_t (VISE_CALL* pauseClose)(void*);
    };
    static Extended ui{};
    const GetUI api=[](void* out,uint32_t bytes) {
        if (bytes<ui.base.size) return 0;
        std::memcpy(out,&ui,ui.base.size);
        return 1;
    };
    int closes=0;
    ui.base.ctx=&closes;
    ui.base.version=VISE_GAMEUI_API_VERSION;
    ui.base.size=sizeof(ui.base);
    CHECK(resumeGame(nullptr)==VISE_ERR_NOT_SUPPORTED);
    CHECK(resumeGame(api)==VISE_ERR_NOT_SUPPORTED);
    ui.base.size=sizeof(ui);
    CHECK(resumeGame(api)==VISE_ERR_NOT_SUPPORTED);
    ui.pauseClose=[](void* ctx) -> vise_status_t {
        ++*static_cast<int*>(ctx);
        return VISE_OK;
    };
    ui.base.size--;
    CHECK(resumeGame(api)==VISE_ERR_NOT_SUPPORTED && closes==0);
    ui.base.size++;
    ++ui.base.version;
    CHECK(resumeGame(api)==VISE_ERR_NOT_SUPPORTED && closes==0);
    --ui.base.version;
    CHECK(resumeGame(api)==VISE_OK && closes==1);
    PauseResume resume;
    CHECK(!resume.shouldClose(999));
    resume.begin(1000);
    CHECK(!resume.shouldClose(1119) && resume.shouldClose(1120));
    CHECK(!resume.shouldClose(1400) && resume.shouldClose(2120));
    CHECK(resume.shouldClose(3120) && !resume.shouldClose(4120) && resume.manual);
    CHECK(!resume.expired(12999) && resume.expired(13000));
    resume.begin(14000);
    CHECK(resume.shouldClose(14120) && !resume.manual);
    resume.resumed=true;
    CHECK(!resume.shouldClose(15120));
    resume.begin(16000);
    CHECK(!resume.shouldClose(28000) && resume.expired(28000));
    GarageInput input;
    input.controller.hid=input.controller.sony=true;
    CHECK(input.sample(0,0,0)==Command::None);
    CHECK(input.prompts(PromptStyle::Auto)==PromptStyle::PlayStation);
    input={};
    const auto enter = 1u << unsigned(Command::Spawn);
    CHECK(input.sample(enter,0,0)==Command::None);
    CHECK(input.sample(0,0,1)==Command::None);
    CHECK(input.sample(0,enter,2)==Command::Spawn && input.pad);
    CHECK(input.sample(0,enter,700)==Command::None);
    CHECK(input.sample(0,0,701)==Command::None);
    const auto left = 1u << unsigned(Command::Up);
    CHECK(input.sample(left,0,702)==Command::Up && !input.pad);
    CHECK(input.prompts(PromptStyle::PlayStation)==PromptStyle::PlayStation);
    CHECK(input.prompts(PromptStyle::Xbox)==PromptStyle::Xbox);
    CHECK(input.prompts(PromptStyle::Auto)==PromptStyle::Keys);
    CHECK(input.sample(left,0,703)==Command::None);
    CHECK(input.sample(left,0,1100)==Command::Up);

    CHECK(input.sample(0,0,1101)==Command::None);
    const auto l1=GarageInput::commandsForPad(XINPUT_GAMEPAD_LEFT_SHOULDER);
    const auto r1=GarageInput::commandsForPad(XINPUT_GAMEPAD_RIGHT_SHOULDER);
    CHECK(input.sample(0,r1,1200)==Command::NextSection && input.pad);
    CHECK(input.sample(0,r1,1800)==Command::None);
    CHECK(input.sample(0,l1,1900)==Command::PrevSection && input.pad);
    CHECK(input.prompts(PromptStyle::Keys)==PromptStyle::Keys);
    CHECK(input.prompts(PromptStyle::Auto)==PromptStyle::Xbox);
    // Background controller input still works. Held keyboard input must be
    // released on return to the game, and Back must not reach native Pause.
    const auto back=GarageInput::commandsForPad(XINPUT_GAMEPAD_B);
    CHECK(input.sample(enter,0,2000,false)==Command::None);
    CHECK(input.sample(enter,r1,2100,false)==Command::NextSection);
    CHECK(input.sample(enter,0,2200,true)==Command::None);
    CHECK(input.sample(0,back,2300,false)==Command::Close);
    CHECK(!input.exitReady(2600));
    CHECK(input.sample(0,0,2650,false)==Command::None);
    CHECK(!input.exitReady(2650));
    CHECK(input.sample(0,back,2700,false)==Command::Close);
    CHECK(!input.exitReady(2800));
    CHECK(input.sample(0,0,2820)==Command::None);
    CHECK(!input.exitReady(2820));
    CHECK(input.exitReady(2940));
    CHECK(input.sample(enter,0,3000)==Command::Spawn);
    CHECK(!input.exitReady(3200));
    const auto normal=garageIcon(false), focus=garageIcon(true);
    CHECK(normal.width==128 && normal.height==128 && focus.rgba.size()==normal.rgba.size());
    size_t lit=0;
    for (size_t i=0;i<normal.rgba.size();i+=4) {
        CHECK(normal.rgba[i+3]==focus.rgba[i+3]);
        if (normal.rgba[i+3]) {
            ++lit;
            CHECK(normal.rgba[i]>focus.rgba[i]);
        }
    }
    CHECK(lit>1000 && lit<8000);
    Fixture f;
    // An unknown game build must not fall back to a generated sound.
    SetEnvironmentVariableW(L"LARP_GAME_DIR",f.root.c_str());
    std::ofstream(f.root/"audio.rpf",std::ios::binary) << "wrong bank";
    MenuBank bank;
    CHECK(!bank.load(f.root) && bank.samples(Cue::Down).empty());
    CHECK(bank.samples(Cue::Silent).empty());
    CHECK(MenuBank::pitch(Cue::Up)==MenuBank::pitch(Cue::Down));
    CHECK(MenuBank::pitch(Cue::Up)>MenuBank::pitch(Cue::Right));
    Sources src{f.root,f.root/"imports",{}};
    for (int i=10;i<=21;++i) {
        const auto id = "car"+std::to_string(i);
        const auto dir = f.package(id);
        std::ofstream(dir/"rvr-installed.txt") << 1000-i;
        std::ofstream(dir/"rvr-identifier.json") << (i==10 ? R"({"make":"ACME","model":"Sport \u00e9"})"
                                                : i==21 ? "bad" : R"({"make":"BRAVO"})");
        png(src.imports/id/"preview.png",red);
        png(src.imports/id/"preview/front-card.png",green);
    }
    const auto cars = catalog(src);
    {
        std::ofstream(src.runner/"mods/stream/vehicles/car21/rvr-installed.txt") << 2000;
        Garage newest;
        newest.load(catalog(src));
        CHECK(newest.selection()->id=="car21");
    }
    CHECK(cars.cars.size()==12 && cars.cars.front().name=="Sport é");
    CHECK(cars.cars.back().name=="car21");
    CHECK(preview(src,"car10",Angle::Front).width==1);
    CHECK(!preview(src,"car10",Angle::Rear));
    const Sources fallback{src.runner,{},f.root/"previews"};
    png(fallback.fallback/"car10_gta5/rear-card.png",green);
    CHECK(preview(fallback,"car10_gta5",Angle::Rear).width==1);
    CHECK(!preview(fallback,"car10_gta5",Angle::Front));
    Garage g;
    Surface s;
    {
        Worker w(src);
        g.load(cars);
        auto command = [&](Command c){ return g.navigate(g.action(c),w); };
        auto frame = [&]{ g.paint(s.draw,w,false,false,false,""); };
        auto wait = [&](size_t count) {
            for (int i=0;i<500 && s.live.size()!=count;++i) { frame(); Sleep(2); }
            CHECK(s.live.size()==count && !s.invalid);
        };
        wait(11);
        CHECK(s.logo && !g.inGrid() && g.count()==12);
        CHECK(cars.cars.front().category=="Aircraft");
        CHECK(g.action(Command::Spawn)==Command::EnterGrid);
        CHECK(command(Command::Spawn)==Cue::Select);
        CHECK(g.inGrid());
        command(Command::Up);
        frame(); wait(5);
        CHECK(g.selection()->id=="car19");
        command(Command::Down);
        frame(); wait(11);
        CHECK(g.selection()->id=="car10");
        CHECK(g.section()==Section::Vehicles && g.action(Command::Spawn)==Command::Spawn);
        CHECK(command(Command::NextSection)==Cue::Right);
        frame();
        CHECK(g.section()==Section::Options && g.action(Command::Spawn)==Command::Inside);
        command(Command::Down);
        CHECK(g.action(Command::Spawn)==Command::View);
        command(Command::Spawn);
        CHECK(!g.showMake());
        CHECK(command(Command::Down)==Cue::Down);
        CHECK(g.action(Command::Spawn)==Command::ToggleSound);
        CHECK(command(Command::Spawn)==Cue::Silent && !g.soundEnabled());
        CHECK(command(Command::Down)==Cue::Silent);
        CHECK(g.spawnEffect()==SpawnEffect::Transporter && g.action(Command::Spawn)==Command::NextEffect);
        CHECK(command(Command::Spawn)==Cue::Silent && g.spawnEffect()==SpawnEffect::Lightning);
        frame();
        CHECK(command(Command::Next)==Cue::Silent && g.spawnEffect()==SpawnEffect::Instant);
        CHECK(command(Command::Previous)==Cue::Silent && g.spawnEffect()==SpawnEffect::Lightning);
        CHECK(command(Command::Previous)==Cue::Silent && g.spawnEffect()==SpawnEffect::Transporter);
        CHECK(command(Command::Up)==Cue::Silent);
        CHECK(command(Command::Spawn)==Cue::Accept && g.soundEnabled());
        CHECK(command(Command::Up)==Cue::Up);
        command(Command::NextSection);
        g.paint(s.draw,w,false,true,false,"");
        CHECK(g.section()==Section::Help && g.action(Command::Spawn)==Command::None);
        CHECK(command(Command::Spawn)==Cue::Silent);
        CHECK(g.action(Command::Inside)==Command::None && g.action(Command::Favorite)==Command::None);
        for (int i=0;i<4;++i) { command(Command::Down); frame(); }
        command(Command::NextSection);
        CHECK(g.section()==Section::Vehicles && g.selection()->id=="car10");
        command(Command::PrevSection);
        command(Command::PrevSection);
        command(Command::Next);
        CHECK(g.showMake());
        command(Command::PrevSection);
        CHECK(g.section()==Section::Vehicles && !s.invalid);
        command(Command::View);
        frame(); wait(3);
        command(Command::View);
        frame(); wait(3);
        command(Command::View);
        for (int i=0;i<500 && !s.unavailable;++i) { frame(); Sleep(2); }
        CHECK(s.unavailable && s.live.size()==2);
        frame();
        CHECK(g.selection()->make=="ACME");
        CHECK(command(Command::Favorite)==Cue::Accept);
        CHECK(command(Command::Close)==Cue::Back);
        CHECK(!g.inDetail() && g.inGrid());
        command(Command::Close);
        CHECK(!g.inGrid() && g.action(Command::Close)==Command::Close);
        command(Command::Down);
        frame(); wait(3);
        CHECK(g.count()==1 && g.selection()->id=="car10");
        command(Command::Down);
        CHECK(!g.selection() && g.action(Command::Spawn)==Command::None);
        g.accepted("car12");
        CHECK(g.selection()->id=="car12");
        command(Command::Down);
        CHECK(g.count()==12);
        command(Command::Next);
        command(Command::Up);
        frame();
        command(Command::Down);
        frame(); wait(11);
        CHECK(g.selection()->id=="car10");
        g.release(s.draw,w);
        CHECK(s.live.empty() && !s.invalid);
    }
    CHECK(catalog(src).favorites==Models{"car10"});
    RoUninitialize();
    return 0;
} catch (const std::exception& e) {
    std::cerr << e.what() << "\n";
    return 1;
}
