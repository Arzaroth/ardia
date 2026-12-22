from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-web-app-clean-up-keeps-containers.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
WINDOWS_ACCEPTED = REPO / 'scripts/windows/engine/accepted-patches.txt'
CONTAINERS = REPO / 'engine/chromium/src/chrome/browser/ardia'
FIXTURE = Path(__file__).resolve().parent / 'fixtures/storage-clean-up'
SOURCE = 'content/browser/storage_partition_impl_map.cc'
COMPILER = shutil.which('clang++') or shutil.which('g++')

HARNESS = r'''#include <cstdlib>
#include <filesystem>
#include <functional>
#include <iostream>
#include <memory>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

#define CHECK(cond, ...) ((cond) ? (void)0 : std::abort())
#define FROM_HERE 0
namespace fs = std::filesystem;
template <class T>
using scoped_refptr = std::shared_ptr<T>;

namespace base {
enum class NotFatalUntil { M160 };
class FilePath {
 public:
  using StringType = std::string;
  FilePath() = default;
  explicit FilePath(fs::path path) : path_(std::move(path)) {}
  bool empty() const { return path_.empty(); }
  bool IsAbsolute() const { return path_.is_absolute(); }
  FilePath BaseName() const { return FilePath(path_.filename()); }
  std::string MaybeAsASCII() const { return path_.string(); }
  FilePath Append(const std::string& name) const { return FilePath(path_ / name); }
  FilePath Append(const FilePath& name) const { return FilePath(path_ / name.path_); }
  std::vector<std::string> GetComponents() const {
    std::vector<std::string> out;
    for (const fs::path& part : path_) {
      out.push_back(part.string());
    }
    return out;
  }
  bool AppendRelativePath(const FilePath& child, FilePath* out) const {
    const fs::path relative = child.path_.lexically_relative(path_);
    if (relative.empty() || relative == "." || *relative.begin() == "..") {
      return false;
    }
    *out = FilePath(relative);
    return true;
  }
  bool operator==(const FilePath& other) const { return path_ == other.path_; }
  const fs::path& value() const { return path_; }

 private:
  fs::path path_;
};
class FileEnumerator {
 public:
  FileEnumerator(const FilePath& root, bool, int) {
    for (const fs::directory_entry& entry : fs::directory_iterator(root.value())) {
      found_.push_back(FilePath(entry.path()));
    }
  }
  FilePath Next() { return at_ < found_.size() ? found_[at_++] : FilePath(); }

 private:
  std::vector<FilePath> found_;
  size_t at_ = 0;
};
class TaskRunner {
 public:
  void PostTask(int, std::function<void()> task) { task(); }
};
bool CreateTemporaryDirInDir(const FilePath& root, const std::string& name, FilePath* out) {
  *out = root.Append(name + "1");
  return fs::create_directory(out->value());
}
bool Move(const FilePath& from, const FilePath& to) {
  fs::rename(from.value(), to.value());
  return true;
}
std::function<void()> GetDeletePathRecursivelyCallback(const FilePath& path) {
  return [path] { fs::remove_all(path.value()); };
}
}

template <>
struct std::hash<base::FilePath> {
  size_t operator()(const base::FilePath& path) const { return fs::hash_value(path.value()); }
};

const int kAllFileTypes = 0;
const std::string kTrashDirname = "trash";

@FUNCTIONS@

int main(int, char** argv) {
  const base::FilePath root{fs::path(argv[1])};
  std::unordered_set<base::FilePath> active;
  for (char** path = argv + 2; *path; ++path) {
    active.insert(root.Append(std::string(*path)));
  }
  BlockingGarbageCollect(root, std::make_shared<base::TaskRunner>(), active);
  for (const fs::directory_entry& entry : fs::directory_iterator(root.value())) {
    std::cout << entry.path().filename().string() << "\n";
  }
}
'''


def function(source, name):
    start = source.index(f'\n{name}(') + 1
    return source[start:source.index('\n}\n', start) + 3]


def patched_source(folder):
    target = Path(folder) / SOURCE
    target.parent.mkdir(parents=True)
    shutil.copy(FIXTURE / SOURCE, target)
    subprocess.run(['patch', '-p1', '--fuzz=0', '-s', '-i', str(PATCH)], cwd=folder, check=True)
    return target.read_text()


class WebAppCleanUpKeepsContainers(unittest.TestCase):
    CONTAINER = 'ardia-container-' + '0A' * 16
    LOADED = 'ardia-container-' + '1B' * 16
    LOOKALIKES = ('ardia-container-', 'ardia-container-notes', 'ardia-container-' + '0A' * 15,
                  'ardia-container-' + '0A' * 17, 'ardia-container-' + '0G' * 16, 'my-ardia-container-' + '0A' * 16)

    def test_every_desktop_platform_gets_the_patch(self):
        self.assertIn(f'chromium {NAME}', SERIES.read_text().splitlines())
        self.assertIn(NAME, WINDOWS_ACCEPTED.read_text().splitlines())

    def test_the_kept_name_is_the_one_containers_use(self):
        prefix = re.search(r'kContainerPartitionPrefix =\s*"([^"]+)"', (CONTAINERS / 'ac_container_partitions.h').read_text())
        code = (CONTAINERS / 'ac_container_partitions.cc').read_text()
        hash_bytes = int(re.search(r'kPartitionHashBytes = (\d+);', code).group(1))
        self.assertIn('base::HexEncode(base::span(digest).first<kPartitionHashBytes>())', code)
        patch = PATCH.read_text()
        self.assertIn(f'kPrefix = "{prefix.group(1)}"', patch)
        self.assertIn(f'kPrefix.size() + {hash_bytes * 2} ', patch)

    @unittest.skipUnless(COMPILER, 'needs a C++ compiler')
    def test_a_clean_up_deletes_unknown_folders_but_never_a_container(self):
        with tempfile.TemporaryDirectory() as folder:
            sources = {'before': (FIXTURE / SOURCE).read_text(), 'after': patched_source(folder)}
            left = {}
            for name, source in sources.items():
                left[name] = self.left_after_clean_up(Path(folder) / name, source)
        known = {'extension', self.LOADED}
        self.assertEqual(left['before'], known, "Chromium's own clean-up takes the container that isn't loaded")
        self.assertEqual(left['after'], known | {self.CONTAINER})

    def left_after_clean_up(self, folder, source):
        root = folder / 'Storage/ext'
        for name in ('extension', 'removed-app', self.CONTAINER, self.LOADED, *self.LOOKALIKES):
            (root / name / 'def').mkdir(parents=True)
            (root / name / 'def/Cookies').write_text(name)
        program = folder / 'clean_up.cc'
        names = ('void NormalizeActivePaths', 'bool IsArdiaContainerFolder', 'void BlockingGarbageCollect')
        functions = [function(source, name) for name in names if f'\n{name}(' in source]
        program.write_text(HARNESS.replace('@FUNCTIONS@', '\n'.join(functions)))
        binary = folder / 'clean_up'
        subprocess.run([COMPILER, '-std=c++20', '-o', str(binary), str(program)], check=True)
        active = ['extension/def', f'{self.LOADED}/def']
        out = subprocess.run([str(binary), str(root), *active], check=True, capture_output=True, text=True).stdout
        for name in out.split():
            self.assertEqual((root / name / 'def/Cookies').read_text(), name)
        return set(out.split())


if __name__ == '__main__':
    unittest.main()
