use chrono::Local;
use image::{DynamicImage, EncodableLayout, ImageBuffer, RgbImage, Rgba};
use plotters::{
    backend::{BitMapBackend, DrawingBackend},
    chart::ChartBuilder,
    coord::Shift,
    drawing::{DrawingArea, IntoDrawingArea},
    element::PathElement,
    series::LineSeries,
    style::{
        BLACK, Color, FontStyle, GREEN, IntoFont, IntoTextStyle, RED, RGBColor, register_font,
        text_anchor::{HPos, Pos, VPos},
    },
};
use resvg::usvg::Font;

use crate::{
    api,
    parsers::weather::parse_weather_data,
    render::{
        display::display_image_from_memory,
        dither::{convert_pixmap_to_epaper_pallete, floyd_steinberg},
        image_util::image_to_pixmap,
    },
    storage::save_image_to_storage,
    types::{
        Day::Today,
        ImageType::Dashboard,
        Stage::{Processed, Raw},
        TimeOfDay::Morning,
    },
};

struct Section<'a> {
    content_area: DrawingArea<BitMapBackend<'a>, Shift>,
    height: u32,
    width: u32,
}

impl<'a> Section<'a> {
    fn new(
        height: u32,
        padding_top: u32,
        padding_bottom: u32,
        padding_left: u32,
        padding_right: u32,
        free_space: &mut DrawingArea<BitMapBackend<'a>, Shift>,
    ) -> Section<'a> {
        let width = 480 - padding_left - padding_right;
        let (content_area, b) = free_space.split_vertically(height + padding_top + padding_bottom);
        let content_area = content_area.shrink((padding_left, padding_top), (width, height));

        let section: Section = Section {
            content_area,
            height,
            width,
        };
        *free_space = b;
        section
    }

    fn draw_line_borders(&self) {
        let style_content = GREEN.stroke_width(1);

        let line_content_top =
            PathElement::new(vec![(0, 0), (self.width as i32, 0)], style_content);
        let line_content_bottom = PathElement::new(
            vec![
                (0, self.height as i32),
                (self.width as i32, self.height as i32),
            ],
            style_content,
        );
        let line_content_left =
            PathElement::new(vec![(0, 0), (0, self.height as i32)], style_content);
        let line_content_right = PathElement::new(
            vec![
                (self.width as i32, 0),
                (self.width as i32, self.height as i32),
            ],
            style_content,
        );

        self.content_area.draw(&line_content_top).unwrap();
        self.content_area.draw(&line_content_bottom).unwrap();
        self.content_area.draw(&line_content_left).unwrap();
        self.content_area.draw(&line_content_right).unwrap();
    }

    fn add_header_text(&self) {
        let now = Local::now();
        let weekday = now.format("%A");
        let month = now.format("%B");
        let day = now.format("%d");

        let text_style = ("yanone", 40)
            .into_font()
            .style(FontStyle::Bold)
            .with_color(BLACK)
            .into_text_style(&self.content_area);
        let day = format!("{weekday}, {day} {month}");
        self.content_area
            .draw_text(&day, &text_style, (0, 20))
            .unwrap();
    }

    async fn add_weather_graph(&self) {
        // let w = api::weather::fetch_wather().await.unwrap();
        // let w = parse_weather_data(w);
        // println!("{:?}", w);

        let data: Vec<(i32, f64)> = vec![
            (6, 1.0),
            (7, 2.2),
            (8, 1.5),
            (9, 2.6),
            (10, -1.2),
            (11, -2.0),
            (12, 0.5),
        ];

        let text_style = ("yanone", 15)
            .into_font()
            .style(FontStyle::Bold)
            .with_color(BLACK)
            .into_text_style(&self.content_area)
            .pos(Pos::new(HPos::Left, VPos::Center));

        let mut chart_builder = ChartBuilder::on(&self.content_area);
        chart_builder.set_left_and_bottom_label_area_size(20);
        let mut chart_context = chart_builder.build_cartesian_2d(6..12, -5.0..5.0).unwrap();

        chart_context
            .draw_series(LineSeries::new(data, &BLACK))
            .unwrap();

        chart_context
            .configure_mesh()
            .disable_mesh()
            .draw()
            .unwrap();
    }
}

fn init_fonts() {
    let bold: &'static [u8] = include_bytes!("../../fonts/YanoneKaffeesatz-Bold.ttf");

    register_font("yanone", FontStyle::Bold, bold).unwrap_or_else(|_| panic!("bad font"));
    register_font("yanone", FontStyle::Normal, bold).unwrap_or_else(|_| panic!("bad font"));
    register_font("sans-serif", FontStyle::Normal, bold).unwrap_or_else(|_| panic!("bad font"));
}

pub async fn run_dashboard_task() {
    init_fonts();
    let mut buf = vec![0u8; (480 * 800 * 3) as usize];

    {
        let mut root = BitMapBackend::with_buffer(&mut buf, (480, 800)).into_drawing_area();

        root.fill(&RGBColor(251, 239, 194)).unwrap();

        let day_section = Section::new(50, 50, 15, 50, 50, &mut root);
        let weather_section = Section::new(200, 15, 15, 50, 50, &mut root);
        let tasks_section = Section::new(200, 15, 15, 50, 50, &mut root);
        let garbage_section = Section::new(160, 15, 50, 50, 50, &mut root);

        day_section.draw_line_borders();
        weather_section.draw_line_borders();
        tasks_section.draw_line_borders();
        garbage_section.draw_line_borders();

        day_section.add_header_text();
        weather_section.add_weather_graph().await;
    }

    let img = RgbImage::from_raw(480, 800, buf).expect("buffer has wrong size");
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    save_image_to_storage(
        Dashboard {
            stage: Raw,
            day: Today,
            time_of_day: Morning,
        },
        png,
    )
    .await
    .unwrap();

    let mut img = image_to_pixmap(DynamicImage::ImageRgb8(img));
    convert_pixmap_to_epaper_pallete(&mut img);
    floyd_steinberg(&mut img);

    let image_bytes = img.encode_png().unwrap();
    save_image_to_storage(
        Dashboard {
            stage: Processed,
            day: Today,
            time_of_day: Morning,
        },
        image_bytes.clone(),
    )
    .await
    .unwrap();

    display_image_from_memory(
        Dashboard {
            stage: Processed,
            day: Today,
            time_of_day: Morning,
        },
        &image_bytes,
    )
    .await;
}
