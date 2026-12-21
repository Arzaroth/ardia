#include "ardia/win/region_shape.h"

#include <cassert>
#include <iostream>
#include <set>
#include <vector>

namespace {

using namespace ardia_win::region_shape;

struct FakeGdi {
  using Region = int;

  int next = 1;
  std::set<int> live;
  int window_region = 0;
  int creates = 0;
  int empties = 0;
  int from_rows = 0;
  std::vector<Row> rows_seen;
  std::vector<Row> first_rows_seen;
  int subtracts = 0;
  int sets = 0;
  int clears = 0;
  int fail_create_at = 0;
  int fail_subtract_at = 0;
  bool fail_set = false;
  bool fail_clear = false;

  Region Make() {
    if (++creates == fail_create_at) {
      return 0;
    }
    live.insert(next);
    return next++;
  }

  Region Empty() {
    ++empties;
    return Make();
  }

  Region FromRows(int, int, int, int, const std::vector<Row>& rows) {
    if (++from_rows == 1) {
      first_rows_seen = rows;
    }
    rows_seen = rows;
    return Make();
  }

  bool Subtract(Region region, Region cut) {
    if (++subtracts == fail_subtract_at) {
      return false;
    }
    return live.count(region) && live.count(cut);
  }

  void Discard(Region region) { live.erase(region); }

  bool Set(Region region) {
    ++sets;
    if (region == 0) {
      window_region = 0;
      return true;
    }
    if (fail_set || !live.count(region)) {
      return false;
    }
    live.erase(region);
    window_region = region;
    return true;
  }

  bool Clear() {
    ++clears;
    if (fail_clear) {
      return false;
    }
    window_region = 0;
    return true;
  }
};

Corners Even(int radius) {
  return {radius, radius, radius, radius};
}

std::vector<Cut> Cuts(int count) {
  std::vector<Cut> cuts;
  for (int index = 0; index < count; ++index) {
    cuts.push_back({10 + index * 20, 10, 30 + index * 20, 30, 4});
  }
  return cuts;
}

bool InsideCircle(int radius, int column, int row) {
  const double dx = radius - (column + 0.5);
  const double dy = radius - (row + 0.5);
  return dx * dx + dy * dy <= static_cast<double>(radius) * radius;
}

void TestEveryCornerPixelFollowsTheCircle() {
  for (int radius = 1; radius <= 40; ++radius) {
    for (int row = 0; row < radius; ++row) {
      const int inset = RowInset(radius, row);
      for (int column = 0; column < radius; ++column) {
        assert((column >= inset) == InsideCircle(radius, column, row));
      }
    }
  }
}

void TestInsetsNeverGrowTowardTheStraightEdge() {
  for (int radius = 1; radius <= 40; ++radius) {
    for (int row = 1; row < radius; ++row) {
      assert(RowInset(radius, row) <= RowInset(radius, row - 1));
    }
    assert(RowInset(radius, radius - 1) == 0);
  }
}

void TestTheRadiusFitsTheShape() {
  assert(FittedRadius(100, 40, 12) == 12);
  assert(FittedRadius(100, 10, 12) == 5);
  assert(FittedRadius(0, 10, 12) == 0);
  assert(FittedRadius(10, 10, 0) == 0);
  assert(FittedRadius(10, 10, -3) == 0);
}

void TestRowsAreSymmetricAndStayInsideTheBounds() {
  const std::vector<Row> rows = RoundedRows(10, 20, 110, 80, 12);
  assert(rows.size() == 25);
  for (size_t index = 0; index < rows.size(); ++index) {
    const Row& row = rows[index];
    const Row& mirror = rows[rows.size() - 1 - index];
    assert(row.left >= 10 && row.right <= 110);
    assert(row.top >= 20 && row.bottom <= 80);
    assert(row.left - 10 == 110 - row.right);
    assert(row.left == mirror.left && row.right == mirror.right);
    assert(row.top - 20 == 80 - mirror.bottom);
  }
  assert(rows.front().top == 20);
  assert(rows.back().bottom == 80);
  assert((rows[12] == Row{10, 32, 110, 68}));
}

void TestRowsCoverTheShapeWithoutGaps() {
  const std::vector<Row> rows = RoundedRows(0, 0, 30, 30, 15);
  int next = 0;
  for (const Row& row : rows) {
    assert(row.top == next);
    assert(row.bottom > row.top);
    next = row.bottom;
  }
  assert(next == 30);
}

bool Covers(const std::vector<Row>& rows, int column, int row) {
  for (const Row& band : rows) {
    if (row >= band.top && row < band.bottom && column >= band.left &&
        column < band.right) {
      return true;
    }
  }
  return false;
}

void TestAPageFlushWithTheWindowRoundsOnlyTheCornersItShares() {
  assert((WindowCorners(200, 0, 600, 600, 800, 600, 8) == Corners{0, 8, 8, 0}));
  assert((WindowCorners(0, 38, 900, 602, 900, 640, 8) == Corners{0, 0, 8, 8}));
  assert((WindowCorners(0, 0, 800, 600, 800, 600, 8) == Corners{8, 8, 8, 8}));
  assert((WindowCorners(-3, -2, 806, 605, 800, 600, 8) == Corners{8, 8, 8, 8}));
}

void TestAFramedPageFollowsTheWindowCornerConcentrically() {
  assert((WindowCorners(4, 4, 792, 592, 800, 600, 8) == Corners{4, 4, 4, 4}));
  assert((WindowCorners(9, 9, 782, 582, 800, 600, 8) == Corners{}));
  assert((WindowCorners(2, 6, 796, 588, 800, 600, 8) == Corners{2, 2, 2, 2}));
}

void TestASquareWindowLeavesThePageSquare() {
  assert(WindowCorners(0, 0, 800, 600, 800, 600, 0).IsSquare());
  assert(WindowCorners(0, 0, 800, 600, 800, 600, -4).IsSquare());
  assert(!WindowCorners(0, 0, 800, 600, 800, 600, 1).IsSquare());
}

void TestTheCardRadiusStillAppliesWhereTheWindowIsSquare() {
  assert((AtLeast(Corners{0, 8, 8, 0}, 4) == Corners{4, 8, 8, 4}));
  assert((AtLeast(Corners{}, 0) == Corners{}));
}

void TestEvenCornersCoverTheSamePixelsAsTheEvenShape() {
  for (int radius = 0; radius <= 20; ++radius) {
    const std::vector<Row> even = RoundedRows(3, 5, 63, 45, radius);
    const std::vector<Row> cornered =
        CorneredRows(3, 5, 63, 45, Corners{radius, radius, radius, radius});
    for (int row = 0; row < 50; ++row) {
      for (int column = 0; column < 70; ++column) {
        assert(Covers(even, column, row) == Covers(cornered, column, row));
      }
    }
  }
}

void TestOnlyTheSharedCornersAreCut() {
  const int radius = 12;
  const std::vector<Row> rows =
      CorneredRows(0, 0, 100, 60, Corners{0, radius, radius, 0});
  for (int row = 0; row < 60; ++row) {
    assert(Covers(rows, 0, row));
    for (int column = 0; column < radius; ++column) {
      const int inside_column = radius - 1 - column;
      const bool top_kept = Covers(rows, 100 - radius + inside_column, row);
      if (row < radius) {
        assert(top_kept == InsideCircle(radius, column, row));
      }
      const bool bottom_kept =
          Covers(rows, 100 - radius + inside_column, 59 - row);
      if (row < radius) {
        assert(bottom_kept == InsideCircle(radius, column, row));
      }
    }
  }
  int next = 0;
  for (const Row& band : rows) {
    assert(band.top == next);
    assert(band.bottom > band.top);
    assert(band.left == 0 && band.right <= 100);
    next = band.bottom;
  }
  assert(next == 60);
}

void TestCornersThatDoNotFitAreCapped() {
  const std::vector<Row> rows =
      CorneredRows(0, 0, 10, 40, Corners{30, 0, 0, 30});
  assert(Covers(rows, 9, 0));
  assert(!Covers(rows, 0, 0));
  assert(Covers(rows, 0, 20));
  assert(!Covers(rows, 0, 39));
  assert(
      (CorneredRows(0, 0, 8, 6, Corners{}) == std::vector<Row>{{0, 0, 8, 6}}));
  assert(CorneredRows(4, 4, 4, 9, Corners{3, 3, 3, 3}).empty());
}

void TestSquareAndEmptyShapes() {
  assert((RoundedRows(1, 2, 9, 7, 0) == std::vector<Row>{{1, 2, 9, 7}}));
  assert(RoundedRows(5, 5, 5, 9, 4).empty());
  assert(RoundedRows(5, 9, 8, 9, 4).empty());
}

void TestAShapeWithNothingToCutLeavesThePageWhole() {
  FakeGdi gdi;
  assert(Apply(gdi, 800, 600, Corners{}, {}));
  assert(gdi.creates == 0);
  assert(gdi.clears == 1);
  assert(gdi.window_region == 0);
}

void TestAnUncutPageWindowThatStaysCutIsReported() {
  FakeGdi gdi;
  gdi.fail_clear = true;
  assert(!Apply(gdi, 800, 600, Corners{}, {}));
}

void TestASquarePageWithAHoleStillGetsAWholeBaseRegion() {
  FakeGdi gdi;
  assert(Apply(gdi, 800, 600, Corners{}, Cuts(1)));
  assert((gdi.first_rows_seen == std::vector<Row>{{0, 0, 800, 600}}));
  assert(gdi.window_region != 0);
  assert(gdi.live.empty());
}

void TestOnlyTheSharedCornersOfThePageAreCutAway() {
  FakeGdi gdi;
  const Corners corners{0, 8, 8, 0};
  assert(Apply(gdi, 800, 600, corners, Cuts(2)));
  assert(gdi.first_rows_seen == CorneredRows(0, 0, 800, 600, corners));
  assert(gdi.live.empty());
}

void TestAShapeIsHandedToTheWindowOnceAndNothingIsLeftOver() {
  FakeGdi gdi;
  assert(Apply(gdi, 800, 600, Even(12), Cuts(3)));
  assert(gdi.creates == 4);
  assert(gdi.sets == 1);
  assert(gdi.window_region != 0);
  assert(gdi.live.empty());
}

void TestARegionTheWindowRefusesIsDeletedAndThePageLeftWhole() {
  FakeGdi gdi;
  assert(Apply(gdi, 800, 600, Even(12), Cuts(2)));
  assert(gdi.window_region != 0);
  gdi.fail_set = true;
  assert(!Apply(gdi, 800, 600, Even(12), Cuts(2)));
  assert(gdi.live.empty());
  assert(gdi.window_region == 0);
}

void TestARegionTheWindowRefusesIsReportedEvenWhenTheWindowKeepsItsOldRegion() {
  FakeGdi gdi;
  assert(Apply(gdi, 800, 600, Even(12), Cuts(2)));
  const int previous = gdi.window_region;
  assert(previous != 0);
  gdi.fail_set = true;
  gdi.fail_clear = true;
  assert(!Apply(gdi, 800, 600, Even(12), Cuts(2)));
  assert(gdi.live.empty());
  assert(gdi.clears == 1);
  assert(gdi.window_region == previous);
}

void TestAThousandRefusedPlacementsLeakNoRegion() {
  FakeGdi gdi;
  gdi.fail_set = true;
  for (int placement = 0; placement < 1000; ++placement) {
    assert(!Apply(gdi, 800, 600, Even(12), Cuts(2)));
    assert(gdi.live.empty());
  }
  assert(gdi.window_region == 0);
}

void TestAFailedBaseRegionIsReportedAndTheStaleShapeDropped() {
  FakeGdi gdi;
  assert(Apply(gdi, 800, 600, Even(12), Cuts(2)));
  assert(gdi.window_region != 0);
  gdi.fail_create_at = gdi.creates + 1;
  assert(!Apply(gdi, 800, 600, Even(12), Cuts(2)));
  assert(gdi.live.empty());
  assert(gdi.window_region == 0);
}

void TestAFailedCutNeverReachesTheWindowHalfMade() {
  for (int failing = 1; failing <= 4; ++failing) {
    FakeGdi gdi;
    gdi.fail_create_at = failing;
    assert(!Apply(gdi, 800, 600, Even(12), Cuts(3)));
    assert(gdi.creates == failing);
    assert(gdi.live.empty());
    assert(gdi.window_region == 0);
    assert(gdi.sets == 0);
  }
}

void TestAFailedCombineNeverReachesTheWindowHalfCut() {
  for (int failing = 1; failing <= 3; ++failing) {
    FakeGdi gdi;
    gdi.fail_subtract_at = failing;
    assert(!Apply(gdi, 800, 600, Even(12), Cuts(3)));
    assert(gdi.live.empty());
    assert(gdi.window_region == 0);
    assert(gdi.sets == 0);
  }
}

void TestARoundedRegionIsHandedToGdiRowByRow() {
  FakeGdi gdi;
  const int region = RoundedRegion(gdi, 10, 20, 110, 80, 12);
  assert(region != 0);
  assert(gdi.from_rows == 1);
  assert(gdi.empties == 0);
  assert(gdi.rows_seen == RoundedRows(10, 20, 110, 80, 12));
}

void TestAnEmptyRectangleIsAnEmptyRegion() {
  FakeGdi gdi;
  assert(RoundedRegion(gdi, 5, 5, 5, 9, 4) != 0);
  assert(gdi.empties == 1);
  assert(gdi.from_rows == 0);
}

void TestARoundedRegionGdiRefusesIsNotReplacedByASquareOne() {
  FakeGdi gdi;
  gdi.fail_create_at = 1;
  assert(RoundedRegion(gdi, 0, 0, 100, 80, 12) == 0);
  assert(gdi.creates == 1);
  assert(gdi.live.empty());
}

}

int main() {
  TestEveryCornerPixelFollowsTheCircle();
  TestInsetsNeverGrowTowardTheStraightEdge();
  TestTheRadiusFitsTheShape();
  TestRowsAreSymmetricAndStayInsideTheBounds();
  TestRowsCoverTheShapeWithoutGaps();
  TestSquareAndEmptyShapes();
  TestAShapeWithNothingToCutLeavesThePageWhole();
  TestAnUncutPageWindowThatStaysCutIsReported();
  TestASquarePageWithAHoleStillGetsAWholeBaseRegion();
  TestOnlyTheSharedCornersOfThePageAreCutAway();
  TestAShapeIsHandedToTheWindowOnceAndNothingIsLeftOver();
  TestARegionTheWindowRefusesIsDeletedAndThePageLeftWhole();
  TestARegionTheWindowRefusesIsReportedEvenWhenTheWindowKeepsItsOldRegion();
  TestAThousandRefusedPlacementsLeakNoRegion();
  TestAFailedBaseRegionIsReportedAndTheStaleShapeDropped();
  TestAFailedCutNeverReachesTheWindowHalfMade();
  TestAFailedCombineNeverReachesTheWindowHalfCut();
  TestARoundedRegionIsHandedToGdiRowByRow();
  TestAnEmptyRectangleIsAnEmptyRegion();
  TestARoundedRegionGdiRefusesIsNotReplacedByASquareOne();
  TestAPageFlushWithTheWindowRoundsOnlyTheCornersItShares();
  TestAFramedPageFollowsTheWindowCornerConcentrically();
  TestASquareWindowLeavesThePageSquare();
  TestTheCardRadiusStillAppliesWhereTheWindowIsSquare();
  TestEvenCornersCoverTheSamePixelsAsTheEvenShape();
  TestOnlyTheSharedCornersAreCut();
  TestCornersThatDoNotFitAreCapped();
  std::cout << "region_shape_test: all assertions passed\n";
  return 0;
}
