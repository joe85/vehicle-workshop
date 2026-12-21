#pragma once
#include "collection.hpp"
#include <condition_variable>
#include <mutex>
#include <optional>
#include <thread>

namespace workshop {
// One pending request, one completed result. An empty model requests discovery.
class Worker {
public:
    explicit Worker(Sources sources);
    ~Worker();
    void request(std::string model);
    void cancel();
    std::optional<Models> takeModels();
    std::optional<Image> takeImage();

private:
    void run();
    Sources sources_;
    std::mutex mutex_;
    std::condition_variable ready_;
    bool stop_ = false;
    uint64_t generation_ = 0;
    std::optional<std::string> pending_;
    std::optional<Models> models_;
    std::optional<Image> image_;
    std::thread thread_;
};
}
