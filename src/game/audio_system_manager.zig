//! Owns a heap-allocated AudioSystem and shares its allocator.
//! AudioSystem.deinit destroys that allocation, so save the allocator before
//! calling it to free the manager afterward.

const std = @import("std");
const AudioSystem = @import("engine-audio").AudioSystem;

pub const AudioSystemManager = struct {
    audio_system: *AudioSystem,

    pub fn init(allocator: std.mem.Allocator) !*AudioSystemManager {
        const self = try allocator.create(AudioSystemManager);
        errdefer allocator.destroy(self);

        self.* = .{
            .audio_system = try AudioSystem.init(allocator),
        };

        return self;
    }

    pub fn deinit(self: *AudioSystemManager) void {
        const allocator = self.audio_system.allocator;
        self.audio_system.deinit();
        allocator.destroy(self);
    }

    pub fn update(self: *AudioSystemManager) void {
        self.audio_system.update();
    }
};
