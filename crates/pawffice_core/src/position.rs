use std::f64::consts::PI;

use crate::{Drawing, Shape, ShapeKind, Transform};

/// Where a shape is on the page.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Position {
    /// x, y, width and height, before rotation.
    pub bbox: [i64; 4],
    /// Degrees clockwise around the center of `bbox`, from 0 up to 360, rounded to 2 decimal places.
    pub rotation: f64,
}

/// In the unit of `Transform::rotation`.
const DEGREE: i64 = 60_000;
const FULL_TURN: i64 = 360 * DEGREE;

/// A shape on the page, before rounding.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub(crate) center: [f64; 2],
    /// Before rotation and never negative.
    pub(crate) size: [f64; 2],
    /// Clockwise, from 0 up to a full turn.
    rotation: i64,
    /// Horizontal and vertical. The shape is flipped first and then rotated.
    pub(crate) flip: [bool; 2],
}

impl Drawing {
    /// Applies all groups around the shape. `None` when the shape does not say where it is.
    pub fn position(&self, shape: &Shape) -> Option<Position> {
        self.frame(shape).map(|frame| frame.position())
    }

    pub(crate) fn frame(&self, shape: &Shape) -> Option<Frame> {
        let own = shape.transform?;
        let frame = Frame {
            center: center(&own),
            size: own.size.map(length),
            rotation: own.rotation.rem_euclid(FULL_TURN),
            flip: [own.flip_horizontal, own.flip_vertical],
        };
        Some(self.in_groups(frame, shape.parent))
    }

    /// Moves a shape from the coordinates inside a group or SmartArt graphic to those of the page.
    pub(crate) fn in_groups(&self, mut frame: Frame, mut parent: Option<usize>) -> Frame {
        while let Some(group) = parent.and_then(|index| self.shapes.get(index)) {
            parent = group.parent;
            if let Some(mut transform) = group.transform {
                // The shapes of a SmartArt graphic start at its corner.
                if group.kind == ShapeKind::SmartArt {
                    transform.child = Some(([0, 0], transform.size));
                }
                frame.apply_group(&transform);
            }
        }
        frame
    }
}

impl Frame {
    pub(crate) fn position(&self) -> Position {
        let [x, y] = self.center;
        let [width, height] = self.size;
        Position {
            bbox: [x - width / 2.0, y - height / 2.0, width, height]
                .map(|value| value.round() as i64),
            rotation: ((self.rotation + 300) / 600 % 36_000) as f64 / 100.0,
        }
    }

    pub(crate) fn sin_cos(&self) -> (f64, f64) {
        sin_cos(self.rotation)
    }

    /// Moves a shape from the coordinates inside a group to those around it.
    fn apply_group(&mut self, group: &Transform) {
        let Self {
            center: [x, y],
            size: [width, height],
            rotation,
            flip: [flip_x, flip_y],
        } = self;
        let [group_x, group_y] = center(group);
        if let Some((child_offset, child_size)) = group.child {
            let scale = |size: i64, child_size: i64| match child_size {
                1.. => length(size) / child_size as f64,
                _ => 1.0,
            };
            let [offset_x, offset_y] = group.offset;
            let [child_x, child_y] = child_offset;
            let [group_width, group_height] = group.size;
            let [child_width, child_height] = child_size;
            let scale_x = scale(group_width, child_width);
            let scale_y = scale(group_height, child_height);
            *x = offset_x as f64 + (*x - child_x as f64) * scale_x;
            *y = offset_y as f64 + (*y - child_y as f64) * scale_y;
            // The width of a shape on its side runs along the y axis.
            let on_its_side = (45 * DEGREE..135 * DEGREE).contains(&(*rotation % (180 * DEGREE)));
            let (width_scale, height_scale) = match on_its_side {
                true => (scale_y, scale_x),
                false => (scale_x, scale_y),
            };
            *width *= width_scale;
            *height *= height_scale;
        }
        if group.flip_horizontal {
            *x = 2.0 * group_x - *x;
            *rotation = -*rotation;
            *flip_x = !*flip_x;
        }
        if group.flip_vertical {
            *y = 2.0 * group_y - *y;
            *rotation = -*rotation;
            *flip_y = !*flip_y;
        }
        let turn = group.rotation.rem_euclid(FULL_TURN);
        let (sin, cos) = sin_cos(turn);
        let (from_x, from_y) = (*x - group_x, *y - group_y);
        *x = group_x + from_x * cos - from_y * sin;
        *y = group_y + from_x * sin + from_y * cos;
        *rotation = (*rotation + turn).rem_euclid(FULL_TURN);
    }
}

fn center(transform: &Transform) -> [f64; 2] {
    let [x, y] = transform.offset;
    let [width, height] = transform.size.map(length);
    [x as f64 + width / 2.0, y as f64 + height / 2.0]
}

fn length(size: i64) -> f64 {
    size.max(0) as f64
}

/// The functions of the standard library can give a different last digit on each platform. `rotation`
/// is from 0 up to a full turn.
fn sin_cos(rotation: i64) -> (f64, f64) {
    let angle = (rotation % (90 * DEGREE)) as f64 / DEGREE as f64 * (PI / 180.0);
    let (mut sin, mut cos) = (0.0, 0.0);
    let mut term = 1.0;
    for step in 0..12 {
        let step = f64::from(4 * step);
        cos += term;
        term *= angle / (step + 1.0);
        sin += term;
        term *= angle / (step + 2.0);
        cos -= term;
        term *= angle / (step + 3.0);
        sin -= term;
        term *= angle / (step + 4.0);
    }
    match rotation / (90 * DEGREE) {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::ShapeKind;

    fn frame(offset: [i64; 2], size: [i64; 2]) -> Transform {
        Transform {
            offset,
            size,
            ..Transform::default()
        }
    }

    fn group(
        offset: [i64; 2],
        size: [i64; 2],
        child_offset: [i64; 2],
        child_size: [i64; 2],
    ) -> Transform {
        Transform {
            child: Some((child_offset, child_size)),
            ..frame(offset, size)
        }
    }

    /// Position of the last shape, where each shape before it is the group of the next one.
    fn nested(transforms: &[Option<Transform>]) -> Option<Position> {
        let shapes = transforms
            .iter()
            .enumerate()
            .map(|(index, &transform)| Shape {
                kind: ShapeKind::Group,
                parent: index.checked_sub(1),
                transform,
                ..Shape::default()
            });
        let drawing = Drawing {
            shapes: shapes.collect(),
            warnings: vec![],
        };
        drawing.position(drawing.shapes.last().unwrap())
    }

    fn place(transforms: &[Transform]) -> ([i64; 4], f64) {
        let transforms: Vec<_> = transforms.iter().copied().map(Some).collect();
        let position = nested(&transforms).unwrap();
        (position.bbox, position.rotation)
    }

    #[test]
    fn outside_a_group() {
        assert_eq!(place(&[frame([-5, 7], [3, 4])]), ([-5, 7, 3, 4], 0.0));
        assert_eq!(place(&[frame([1, 2], [-3, 4])]), ([1, 2, 0, 4], 0.0));
        assert_eq!(nested(&[None]), None);
    }

    #[test]
    fn rotation_is_from_0_up_to_360_with_2_decimals() {
        for (rotation, degrees) in [
            (-90 * DEGREE, 270.0),
            (360 * DEGREE, 0.0),
            (725 * DEGREE, 5.0),
            (299, 0.0),
            (300, 0.01),
            (360 * DEGREE - 1, 0.0),
            (2_712_345, 45.21),
            (i64::MIN, 287.07),
        ] {
            let shape = Transform {
                rotation,
                ..frame([0, 0], [10, 10])
            };
            assert_eq!(place(&[shape]).1, degrees, "{rotation}");
        }
    }

    #[test]
    fn a_group_moves_and_scales() {
        let outer = group([1000, 2000], [200, 300], [10, 20], [100, 100]);
        assert_eq!(
            place(&[outer, frame([30, 40], [5, 7])]),
            ([1040, 2060, 10, 21], 0.0)
        );
        let inner = group([10, 20], [100, 100], [0, 0], [50, 50]);
        assert_eq!(
            place(&[outer, inner, frame([5, 5], [5, 5])]),
            ([1020, 2030, 20, 30], 0.0)
        );
    }

    #[test]
    fn rounds_to_the_nearest_unit() {
        let thirds = group([0, 0], [100, 100], [0, 0], [300, 300]);
        assert_eq!(place(&[thirds, frame([5, -5], [8, 4])]).0, [2, -2, 3, 1]);
    }

    #[test]
    fn a_shape_on_its_side_scales_along_its_other_axis() {
        let outer = group([0, 0], [200, 100], [0, 0], [100, 100]);
        for (degrees, size) in [
            (0, [80, 20]),
            (44, [80, 20]),
            (45, [40, 40]),
            (90, [40, 40]),
            (134, [40, 40]),
            (135, [80, 20]),
            (270, [40, 40]),
        ] {
            let shape = Transform {
                rotation: degrees * DEGREE,
                ..frame([30, 40], [40, 20])
            };
            let ([x, y, width, height], rotation) = place(&[outer, shape]);
            assert_eq!([width, height], size, "{degrees}");
            assert_eq!([2 * x + width, 2 * y + height], [200, 100], "{degrees}");
            assert_eq!(rotation, degrees as f64);
        }
    }

    #[test]
    fn a_flipped_group_mirrors_the_place_and_the_rotation() {
        let shape = Transform {
            rotation: 30 * DEGREE,
            ..frame([0, 10], [20, 10])
        };
        let outer = group([0, 0], [100, 100], [0, 0], [100, 100]);
        let horizontal = Transform {
            flip_horizontal: true,
            ..outer
        };
        assert_eq!(place(&[horizontal, shape]), ([80, 10, 20, 10], 330.0));
        let vertical = Transform {
            flip_vertical: true,
            ..outer
        };
        assert_eq!(place(&[vertical, shape]), ([0, 80, 20, 10], 330.0));
        let both = Transform {
            flip_vertical: true,
            ..horizontal
        };
        assert_eq!(place(&[both, shape]), ([80, 80, 20, 10], 30.0));
    }

    #[test]
    fn a_rotated_group_turns_the_place_and_adds_its_rotation() {
        let shape = Transform {
            rotation: 300 * DEGREE,
            ..frame([0, 40], [20, 20])
        };
        let turned = |degrees| Transform {
            rotation: degrees * DEGREE,
            ..group([0, 0], [100, 100], [0, 0], [100, 100])
        };
        assert_eq!(place(&[turned(90), shape]), ([40, 0, 20, 20], 30.0));
        assert_eq!(place(&[turned(180), shape]), ([80, 40, 20, 20], 120.0));
        assert_eq!(place(&[turned(-90), shape]), ([40, 80, 20, 20], 210.0));
        assert_eq!(place(&[turned(30), shape]), ([5, 20, 20, 20], 330.0));
        let above = frame([0, 0], [20, 20]);
        assert_eq!(place(&[turned(90), above]).0, [80, 0, 20, 20]);
        assert_eq!(place(&[turned(30), above]).0, [25, -15, 20, 20]);
        // The flip comes before the rotation.
        let flipped = Transform {
            flip_horizontal: true,
            ..turned(90)
        };
        assert_eq!(place(&[flipped, shape]), ([40, 80, 20, 20], 150.0));
    }

    /// Settings from three test decks of LibreOffice. The expected positions were calculated without
    /// pawffice, and they match the picture that PowerPoint saved in each deck.
    #[test]
    fn groups_are_where_powerpoint_draws_them() {
        let turned = |degrees, transform| Transform {
            rotation: degrees * DEGREE,
            ..transform
        };
        let upside_down = |transform| Transform {
            flip_vertical: true,
            ..transform
        };

        // tdf141463_GroupTransform.pptx
        let squashed = turned(
            20,
            group(
                [1_800_000, 1_440_000],
                [5_760_000, 2_880_000],
                [1_440_000, 720_000],
                [5_760_000, 4_320_000],
            ),
        );
        let red = turned(80, frame([2_879_207, 2_160_000], [2_880_000, 1_440_000]));
        let green = frame([1_440_000, 720_000], [5_760_000, 4_320_000]);
        assert_eq!(
            place(&[squashed, red]),
            ([3_719_255, 2_159_729, 1_920_000, 1_440_000], 100.0)
        );
        assert_eq!(
            place(&[squashed, green]),
            ([1_800_000, 1_440_000, 5_760_000, 2_880_000], 20.0)
        );

        // tdf100065.pptx
        let rotated = turned(
            20,
            group(
                [898_458, 1_638_419],
                [3_600_000, 2_450_868],
                [4_296_000, 690_464],
                [3_600_000, 2_450_868],
            ),
        );
        let rectangle = frame([4_296_000, 690_464], [3_600_000, 1_800_000]);
        let text = Transform {
            flip_horizontal: true,
            ..frame([5_430_000, 2_772_000], [1_327_351, 369_332])
        };
        assert_eq!(
            place(&[rotated, rectangle]),
            ([1_009_763, 1_658_045, 3_600_000, 1_800_000], 20.0)
        );
        assert_eq!(
            place(&[rotated, text]),
            ([1_676_635, 3_656_394, 1_327_351, 369_332], 20.0)
        );
        let flipped = upside_down(group(
            [7_239_698, 1_879_134],
            [2_265_029, 3_179_427],
            [7_239_698, 1_879_134],
            [2_265_029, 3_179_427],
        ));
        let lightning = turned(180, frame([7_239_699, 2_986_481], [2_265_028, 2_072_080]));
        let rectangle = frame([7_239_698, 1_879_134], [2_265_029, 956_345]);
        assert_eq!(
            place(&[flipped, lightning]),
            ([7_239_699, 1_879_134, 2_265_028, 2_072_080], 180.0)
        );
        assert_eq!(
            place(&[flipped, rectangle]),
            ([7_239_698, 4_102_216, 2_265_029, 956_345], 0.0)
        );

        // tdf131082.pptx
        let scaled = group(
            [3_397_194, 2_761_043],
            [6_064_362, 1_252_947],
            [3_340_741, 3_031_930],
            [5_750_624, 1_188_126],
        );
        let flipped = upside_down(group(
            [3_340_741, 3_031_930],
            [5_750_624, 1_188_126],
            [6_035_151, 1_964_828],
            [5_750_624, 1_188_126],
        ));
        let on_its_side = turned(270, frame([9_484_424, 349_276], [685_800, 3_916_903]));
        let upright = frame([6_374_082, 2_305_821], [1_497_172, 490_855]);
        let small = upside_down(frame([6_035_151, 2_720_363], [434_974, 432_591]));
        let text = frame([5_767_213, 3_658_266], [3_048_000, 437_781]);
        assert_eq!(
            place(&[scaled, flipped, on_its_side]),
            ([7_034_650, 1_587_084, 723_215, 4_130_598], 90.0)
        );
        assert_eq!(
            place(&[scaled, flipped, upright]),
            ([3_754_616, 3_136_759, 1_578_854, 517_635], 0.0)
        );
        assert_eq!(
            place(&[scaled, flipped, small]),
            ([3_397_194, 2_761_043, 458_705, 456_192], 0.0)
        );
        assert_eq!(
            place(&[scaled, text]),
            ([5_956_048, 3_421_550, 3_214_290, 461_665], 0.0)
        );
    }

    #[test]
    fn a_group_without_a_size_or_coordinates_does_not_scale() {
        let shape = frame([15, 25], [3, 4]);
        for (outer, expected) in [
            (
                group([100, 200], [50, 0], [10, 20], [25, 0]),
                [110, 205, 6, 4],
            ),
            (
                group([100, 200], [0, 0], [10, 20], [0, 0]),
                [105, 205, 3, 4],
            ),
            (frame([100, 200], [50, 50]), [15, 25, 3, 4]),
        ] {
            assert_eq!(place(&[outer, shape]).0, expected);
        }
        assert_eq!(nested(&[None, Some(shape)]).unwrap().bbox, [15, 25, 3, 4]);
    }

    #[test]
    fn sine_and_cosine() {
        for rotation in (0..360 * DEGREE).step_by(7919) {
            let (sin, cos) = sin_cos(rotation);
            let expected = (rotation as f64 / DEGREE as f64).to_radians().sin_cos();
            assert!(
                (sin - expected.0).abs() < 1e-14 && (cos - expected.1).abs() < 1e-14,
                "{rotation}"
            );
        }
        assert_eq!(
            [0, 90, 180, 270].map(|degrees| sin_cos(degrees * DEGREE)),
            [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)]
        );
    }

    /// Ordinary numbers, zero and the ends of the range.
    fn extreme() -> impl Strategy<Value = i64> {
        prop_oneof![
            any::<i64>(),
            -1000..1000_i64,
            Just(0),
            Just(i64::MIN),
            Just(i64::MAX)
        ]
    }

    fn any_transform() -> impl Strategy<Value = Option<Transform>> {
        let pair = || [extreme(), extreme()];
        let fields = (
            pair(),
            pair(),
            proptest::option::of((pair(), pair())),
            extreme(),
            any::<bool>(),
            any::<bool>(),
        );
        proptest::option::weighted(
            0.9,
            fields.prop_map(
                |(offset, size, child, rotation, flip_horizontal, flip_vertical)| Transform {
                    offset,
                    size,
                    child,
                    rotation,
                    flip_horizontal,
                    flip_vertical,
                },
            ),
        )
    }

    /// Larger than any coordinate that PowerPoint accepts.
    const LARGE: i64 = 1 << 45;

    proptest! {
        #[test]
        fn any_group_gives_a_usable_position(transforms in proptest::collection::vec(any_transform(), 1..8)) {
            let position = nested(&transforms);
            prop_assert_eq!(position.is_some(), transforms.last().unwrap().is_some());
            if let Some(Position { bbox: [_, _, width, height], rotation }) = position {
                prop_assert!(width >= 0 && height >= 0);
                prop_assert!((0.0..360.0).contains(&rotation));
            }
        }

        #[test]
        fn a_group_with_unchanged_coordinates_changes_nothing(
            offset in [-LARGE..LARGE, -LARGE..LARGE],
            size in [0..LARGE, 0..LARGE],
            group_offset in [-LARGE..LARGE, -LARGE..LARGE],
            group_size in [0..LARGE, 0..LARGE],
        ) {
            let outer = group(group_offset, group_size, group_offset, group_size);
            prop_assert_eq!(place(&[outer, frame(offset, size)]).0, [offset[0], offset[1], size[0], size[1]]);
        }

        /// Whatever a group does, a shape that fills it ends up in the same place as the group.
        #[test]
        fn a_shape_that_fills_a_group_is_where_the_group_is(
            offset in [-LARGE..LARGE, -LARGE..LARGE],
            size in [0..LARGE, 0..LARGE],
            child_offset in [-LARGE..LARGE, -LARGE..LARGE],
            child_size in [1..LARGE, 1..LARGE],
            rotation in any::<i64>(),
            flips in any::<[bool; 2]>(),
        ) {
            let outer = Transform {
                rotation,
                flip_horizontal: flips[0],
                flip_vertical: flips[1],
                ..group(offset, size, child_offset, child_size)
            };
            let (own, own_rotation) = place(&[outer]);
            let (filled, filled_rotation) = place(&[outer, frame(child_offset, child_size)]);
            prop_assert_eq!(own_rotation, filled_rotation);
            for (a, b) in own.into_iter().zip(filled) {
                prop_assert!((a - b).abs() <= 1, "{:?} {:?}", own, filled);
            }
        }
    }
}
