#include "fixtures.hpp"
#include "garage.hpp"
#include <SDL3/SDL.h>

using namespace workshop;

// Runs in its own process. The virtual joystick is visible only to this SDL
// instance. Never send simulated input to the user's desktop or live game.
int main(int argc, char** argv) try {
    if (argc==2 && std::string_view(argv[1])=="--probe-sony") {
        auto hid=openHid();
        for (int i=0;i<100;++i) {
            if (readControllers(hid.get()).hid) {
                std::cout<<"PlayStation HID input report received\n";
                return 0;
            }
            Sleep(20);
        }
        return 1;
    }
    CHECK(SDL_Init(SDL_INIT_GAMEPAD));
    SDL_VirtualJoystickDesc desc{};
    SDL_INIT_INTERFACE(&desc);
    desc.type=SDL_JOYSTICK_TYPE_GAMEPAD;
    desc.nbuttons=15;
    desc.naxes=6;
    desc.name="Workshop test controller";
    auto id=SDL_AttachVirtualJoystick(&desc);
    CHECK(id && SDL_IsGamepad(id));
    auto device=SDL_OpenGamepad(id);
    CHECK(device);
    auto stick=SDL_GetGamepadJoystick(device);
    CHECK(stick);
    GarageInput input;
    uint64_t now{};
    auto sample=[&] {
        SDL_UpdateGamepads();
        auto state=readControllers();
        CHECK(state.sdl);
        CHECK(SDL_GetGamepadFromID(id)==device);
        now+=30;
        return input.sample(0,GarageInput::commandsForPad(state.buttons),now);
    };
    CHECK(sample()==Command::None);
    auto press=[&](int button,Command expected) {
        CHECK(SDL_SetJoystickVirtualButton(stick,button,true));
        const auto actual=sample();
        CHECK(actual==expected && input.pad);
        CHECK(sample()==Command::None);
        CHECK(SDL_SetJoystickVirtualButton(stick,button,false));
        CHECK(sample()==Command::None);
        return actual;
    };
    press(SDL_GAMEPAD_BUTTON_LEFT_SHOULDER,Command::PrevSection);
    press(SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER,Command::NextSection);
    press(SDL_GAMEPAD_BUTTON_DPAD_UP,Command::Up);
    press(SDL_GAMEPAD_BUTTON_DPAD_DOWN,Command::Down);
    press(SDL_GAMEPAD_BUTTON_DPAD_LEFT,Command::Previous);
    press(SDL_GAMEPAD_BUTTON_DPAD_RIGHT,Command::Next);
    press(SDL_GAMEPAD_BUTTON_SOUTH,Command::Spawn);
    press(SDL_GAMEPAD_BUTTON_EAST,Command::Close);
    press(SDL_GAMEPAD_BUTTON_WEST,Command::View);
    press(SDL_GAMEPAD_BUTTON_NORTH,Command::Favorite);
    press(SDL_GAMEPAD_BUTTON_BACK,Command::Inside);
    CHECK(SDL_SetJoystickVirtualAxis(stick,SDL_GAMEPAD_AXIS_LEFTY,4000));
    CHECK(sample()==Command::None);
    CHECK(SDL_SetJoystickVirtualAxis(stick,SDL_GAMEPAD_AXIS_LEFTY,-24576));
    CHECK(sample()==Command::Up);
    CHECK(SDL_SetJoystickVirtualAxis(stick,SDL_GAMEPAD_AXIS_LEFTY,0));
    CHECK(sample()==Command::None);
    // This test has no foreground game window. Exercise the real polling
    // path, including the keyboard focus filter, with the virtual pad.
    GarageInput background;
    CHECK(background.poll()==Command::None);
    background.press(VK_RETURN);
    CHECK(background.poll()==Command::None);
    CHECK(SDL_SetJoystickVirtualButton(stick,SDL_GAMEPAD_BUTTON_EAST,true));
    SDL_UpdateGamepads();
    CHECK(background.poll()==Command::Close && background.pad);
    CHECK(SDL_SetJoystickVirtualButton(stick,SDL_GAMEPAD_BUTTON_EAST,false));
    SDL_UpdateGamepads();
    CHECK(background.poll()==Command::None);
    background.releaseController();
    Fixture f;
    Worker worker({f.root,f.root/"imports",{}});
    Garage garage;
    Catalog cars;
    cars.cars={{"a","Test","A","Cars"},{"b","Test","B","Cars"}};
    garage.load(std::move(cars));
    auto navigate=[&](int b,Command cmd) {
        const auto action=garage.action(press(b,cmd));
        garage.navigate(action,worker);
        return action;
    };
    navigate(SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER,Command::NextSection);
    CHECK(garage.section()==Section::Options);
    navigate(SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER,Command::NextSection);
    CHECK(garage.section()==Section::Help);
    CHECK(navigate(SDL_GAMEPAD_BUTTON_SOUTH,Command::Spawn)==Command::None);
    navigate(SDL_GAMEPAD_BUTTON_LEFT_SHOULDER,Command::PrevSection);
    navigate(SDL_GAMEPAD_BUTTON_LEFT_SHOULDER,Command::PrevSection);
    CHECK(garage.section()==Section::Vehicles);
    CHECK(navigate(SDL_GAMEPAD_BUTTON_SOUTH,Command::Spawn)==Command::EnterGrid);
    CHECK(garage.inGrid());
    navigate(SDL_GAMEPAD_BUTTON_DPAD_RIGHT,Command::Next);
    CHECK(garage.selection()->id=="b");
    navigate(SDL_GAMEPAD_BUTTON_WEST,Command::View);
    CHECK(garage.inDetail());
    CHECK(navigate(SDL_GAMEPAD_BUTTON_EAST,Command::Close)==Command::LeavePhoto);
    CHECK(!garage.inDetail() && garage.inGrid());
    CHECK(navigate(SDL_GAMEPAD_BUTTON_EAST,Command::Close)==Command::LeaveGrid);
    CHECK(!garage.inGrid());
    CHECK(navigate(SDL_GAMEPAD_BUTTON_EAST,Command::Close)==Command::Close);
    SDL_CloseGamepad(device);
    CHECK(SDL_DetachVirtualJoystick(id));
    SDL_Quit();
    std::cout<<"SDL3 face buttons, bumpers, D-pad, Share and stick passed\n";
    return 0;
} catch (const std::exception& e) {
    std::cerr<<e.what()<<" "<<SDL_GetError()<<"\n";
    SDL_Quit();
    return 1;
}
