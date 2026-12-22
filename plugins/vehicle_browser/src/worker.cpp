#include "worker.hpp"
#include <windows.h>
#include <objbase.h>
#include <utility>

namespace workshop {
Worker::Worker(Sources sources) : sources_(std::move(sources)), thread_([this]{ run(); }) {}

Worker::~Worker() {
    {
        std::lock_guard lock(mutex_);
        stop_ = true;
    }
    ready_.notify_one();
    thread_.join();
}

void Worker::request(std::string model) {
    std::lock_guard lock(mutex_);
    ++generation_;
    image_.reset();
    pending_ = std::move(model);
    ready_.notify_one();
}

void Worker::cancel() {
    std::lock_guard lock(mutex_);
    ++generation_;
    image_.reset();
    pending_.reset();
}

std::optional<Models> Worker::takeModels() {
    std::lock_guard lock(mutex_);
    return std::exchange(models_, {});
}

std::optional<Image> Worker::takeImage() {
    std::lock_guard lock(mutex_);
    return std::exchange(image_, {});
}

void Worker::run() {
    const auto com = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    for (;;) {
        std::unique_lock lock(mutex_);
        ready_.wait(lock, [this]{ return stop_ || pending_; });
        if (stop_) break;
        auto model = std::move(*pending_);
        pending_.reset();
        const auto generation = generation_;
        lock.unlock();

        Models ids;
        Image image;
        try {
            if (model.empty()) ids = discover(sources_.runner);
            else if (SUCCEEDED(com)) image = preview(sources_, model);
        } catch (...) {
            // An unreadable collection or image has an empty result.
        }
        lock.lock();
        if (generation != generation_) continue;
        if (model.empty()) models_ = std::move(ids);
        else image_ = std::move(image);
    }
    if (SUCCEEDED(com)) CoUninitialize();
}
}
